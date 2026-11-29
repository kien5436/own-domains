use crate::platform::host_installer;
#[cfg(target_os = "macos")]
use crate::privilege::setup_user;
use clap::{Parser, Subcommand};
use own_domains_client::{Client, ClientError, LifecycleError, connect_or_launch, stop_and_wait};
use own_domains_core::{
    ApplyStatus, Diagnostic, DomainService, MappingInput, MappingPatch, Settings, SettingsStore,
    default_state_dir,
};
use own_domains_daemon::{
    DaemonState, ProcessLock, UnavailableRuntimeBackend,
    platform::{
        SetupApplyResult, SetupFailure, SetupPreview, SetupRequest, UninstallRequest,
        runtime_backend,
    },
};
use own_domains_protocol::{Command, CommandResult, Endpoint, ProtocolError};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

#[derive(Debug, Parser)]
#[command(name = "own-domains", version, about = "Manage local .own domains")]
pub struct Cli {
    #[arg(long, global = true)]
    pub state_dir: Option<PathBuf>,
    #[arg(long, global = true)]
    pub socket: Option<PathBuf>,
    #[arg(long, global = true)]
    pub pipe: Option<String>,
    #[arg(long, global = true)]
    pub json: bool,
    #[command(subcommand)]
    pub command: CliCommand,
}

impl Cli {
    pub fn try_parse_from<I, T>(arguments: I) -> Result<Self, clap::Error>
    where
        I: IntoIterator<Item = T>,
        T: Into<std::ffi::OsString> + Clone,
    {
        <Self as Parser>::try_parse_from(arguments)
    }
}

#[derive(Debug, Subcommand)]
pub enum CliCommand {
    Start,
    Stop,
    Status,
    List,
    Add {
        hostname: String,
        #[arg(long)]
        port: u32,
        #[arg(long)]
        revision: u64,
        #[arg(long)]
        https: bool,
    },
    Edit {
        hostname: String,
        #[arg(long)]
        port: Option<u32>,
        #[arg(long)]
        revision: u64,
        #[arg(long)]
        https: Option<bool>,
    },
    Enable {
        hostname: String,
        #[arg(long)]
        revision: u64,
    },
    Disable {
        hostname: String,
        #[arg(long)]
        revision: u64,
    },
    Remove {
        hostname: String,
        #[arg(long)]
        revision: u64,
    },
    Doctor,
    Autostart {
        #[command(subcommand)]
        action: AutostartAction,
        #[arg(long)]
        dry_run: bool,
    },
    Setup {
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        lan_address: String,
        #[cfg_attr(target_os = "macos", arg(long))]
        #[cfg_attr(not(target_os = "macos"), arg(long, default_value = ""))]
        interface: String,
    },
    Uninstall {
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        purge: bool,
    },
}

#[derive(Clone, Copy, Debug, Subcommand)]
pub enum AutostartAction {
    Enable,
    Disable,
    Status,
}

pub struct CommandOutput {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl CommandOutput {
    fn success(stdout: String) -> Self {
        Self {
            exit_code: 0,
            stdout,
            stderr: String::new(),
        }
    }
    fn error(exit_code: i32, error: impl ToString) -> Self {
        Self {
            exit_code,
            stdout: String::new(),
            stderr: format!("{}\n", error.to_string()),
        }
    }
}

pub fn execute(cli: Cli) -> CommandOutput {
    // Bare invocation uses the platform default so GUI and CLI share one
    // registry; explicit --state-dir still wins everywhere below.
    let state_dir = match cli.state_dir.clone().or_else(default_state_dir) {
        Some(dir) => dir,
        None => {
            return CommandOutput::error(
                2,
                "unable to determine a state directory: pass --state-dir",
            );
        }
    };
    if let CliCommand::Setup {
        dry_run,
        lan_address,
        interface,
    } = &cli.command
    {
        return execute_setup(!*dry_run, &state_dir, lan_address, interface);
    }
    if let CliCommand::Uninstall { dry_run, purge } = &cli.command {
        return execute_uninstall(!*dry_run, *purge, &state_dir);
    }
    if let CliCommand::Autostart { action, dry_run } = &cli.command {
        return execute_autostart(*action, *dry_run, &cli, &state_dir);
    }
    // Root already has direct pf/file access, so diagnose in-process:
    // asking the unprivileged daemon would only produce permission-denied
    // warnings instead of real evidence.
    if matches!(cli.command, CliCommand::Doctor) && doctor_prefers_in_process(current_euid()) {
        return match offline_diagnostics(&state_dir) {
            Ok(items) => render(CommandResult::Diagnostics(items), cli.json, None),
            Err(error) => error,
        };
    }
    let endpoint = match endpoint_for(&cli, &state_dir) {
        Ok(endpoint) => endpoint,
        Err(output) => return output,
    };
    // Start waits for sidecar readiness inside the daemon (two bounded
    // probes plus spawn margin); cold boots observed near 30 s, so the
    // request budget is twice the combined readiness deadlines. Stop may
    // wait out two graceful sidecar shutdowns (5 s each) plus the setup
    // server. Everything else only needs the full inspector sweep to
    // finish, which spawns ~20 short-lived helpers; 15 s covers slow or
    // loaded hosts while still failing fast on a wedged daemon (Linux
    // reports read-timeout expiry as EAGAIN, translated to a proper
    // timeout error by the client).
    let client_timeout = match &cli.command {
        CliCommand::Start => Duration::from_secs(120),
        CliCommand::Stop => Duration::from_secs(30),
        _ => Duration::from_secs(15),
    };
    match Client::with_timeout(&endpoint, client_timeout) {
        Ok(client) if matches!(cli.command, CliCommand::Stop) => {
            match stop_and_wait(&client, &endpoint, Duration::from_secs(5)) {
                Ok(()) => render(
                    CommandResult::Runtime(own_domains_protocol::RuntimeStatus::Stopped),
                    cli.json,
                    None,
                ),
                Err(LifecycleError::Client(error)) => client_error(error),
                Err(error) => CommandOutput::error(5, error),
            }
        }
        Ok(client) => run_live(&client, &cli.command, cli.json),
        Err(ClientError::DaemonUnavailable { .. }) => run_offline(&cli, &state_dir, &endpoint),
        Err(error) => client_error(error),
    }
}

fn endpoint_for(cli: &Cli, state_dir: &Path) -> Result<Endpoint, CommandOutput> {
    match (&cli.socket, &cli.pipe) {
        (Some(_), Some(_)) => Err(CommandOutput::error(2, "use either --socket or --pipe")),
        (_, Some(name)) => match Endpoint::named_pipe(name.clone()) {
            Ok(endpoint) => Ok(endpoint),
            Err(message) => Err(CommandOutput::error(2, message)),
        },
        (Some(path), None) => Ok(Endpoint::unix(path.clone())),
        (None, None) => match Endpoint::default_for_state_dir(state_dir) {
            Ok(endpoint) => Ok(endpoint),
            Err(message) => Err(CommandOutput::error(2, message)),
        },
    }
}

/// Headless autostart at OS login for CLI users. The OS entry is separate
/// from the desktop app's login item; both share the daemon `launchOnLogin`
/// flag. Settings persist before the OS entry syncs, so a stale revision
/// surfaces before any host change.
fn execute_autostart(
    action: AutostartAction,
    dry_run: bool,
    cli: &Cli,
    state_dir: &Path,
) -> CommandOutput {
    if cfg!(target_os = "windows") {
        return CommandOutput::error(3, "autostart is not supported on Windows yet");
    }
    if !cfg!(any(target_os = "macos", target_os = "linux")) {
        return CommandOutput::error(3, "autostart is unsupported on this platform");
    }
    let stored = SettingsStore::new(state_dir).load().unwrap_or_default();
    if matches!(action, AutostartAction::Status) {
        return match crate::platform::autostart::probe() {
            Ok(entries) => render_autostart(
                stored.launch_on_login(),
                stored.revision,
                entries.cli_enabled,
                entries.app_present,
                false,
                cli.json,
            ),
            Err(error) => {
                CommandOutput::error(4, format!("unable to probe login entries: {error}"))
            }
        };
    }
    let enabled = matches!(action, AutostartAction::Enable);
    let revision = stored.revision;
    if dry_run {
        let entries = crate::platform::autostart::probe().ok();
        return render_autostart(
            enabled,
            revision + 1,
            entries
                .map(|entries| entries.cli_enabled || enabled)
                .unwrap_or(enabled),
            entries.map(|entries| entries.app_present).unwrap_or(false),
            true,
            cli.json,
        );
    }
    let updated = match set_launch_on_login_live(cli, state_dir, enabled, revision) {
        Ok(settings) => settings,
        Err(output) => return output,
    };
    if let Err(error) = crate::platform::autostart::set_enabled(
        enabled,
        &crate::platform::daemon_executable(),
        state_dir,
    ) {
        return CommandOutput::error(
            4,
            format!("saved launchOnLogin but the OS entry failed: {error}",),
        );
    }
    match crate::platform::autostart::probe() {
        Ok(entries) => render_autostart(
            updated.launch_on_login(),
            updated.revision,
            entries.cli_enabled,
            entries.app_present,
            false,
            cli.json,
        ),
        Err(error) => CommandOutput::error(4, format!("entry synced but probing failed: {error}")),
    }
}

fn set_launch_on_login_live(
    cli: &Cli,
    state_dir: &Path,
    enabled: bool,
    revision: u64,
) -> Result<Settings, CommandOutput> {
    let endpoint = endpoint_for(cli, state_dir)?;
    match Client::with_timeout(&endpoint, Duration::from_secs(15)) {
        Ok(client) => {
            let current = match client.request(Command::List) {
                Ok(CommandResult::Settings(settings)) => settings,
                Ok(_) => {
                    return Err(CommandOutput::error(
                        4,
                        "daemon returned unexpected list result",
                    ));
                }
                Err(error) => return Err(client_error(error)),
            };
            match client.request(Command::UpdateAutostart {
                enabled,
                expected_revision: current.revision,
            }) {
                Ok(CommandResult::Mutation(mutation)) => Ok(mutation.settings),
                Ok(_) => Err(CommandOutput::error(
                    4,
                    "daemon returned unexpected mutation result",
                )),
                Err(error) => Err(client_error(error)),
            }
        }
        Err(ClientError::DaemonUnavailable { .. }) => {
            let _lock = match ProcessLock::acquire(state_dir) {
                Ok(lock) => lock,
                Err(error) => return Err(CommandOutput::error(4, error)),
            };
            let state = DaemonState::new(
                DomainService::new(SettingsStore::new(state_dir)),
                Arc::new(UnavailableRuntimeBackend),
            );
            match state.handle(own_domains_protocol::RequestEnvelope {
                protocol_version: own_domains_protocol::PROTOCOL_VERSION,
                request_id: "autostart".into(),
                command: Command::UpdateAutostart {
                    enabled,
                    expected_revision: revision,
                },
            }) {
                own_domains_protocol::ResponseEnvelope {
                    result: Ok(CommandResult::Mutation(mutation)),
                    ..
                } => Ok(mutation.settings),
                own_domains_protocol::ResponseEnvelope { result: Ok(_), .. } => Err(
                    CommandOutput::error(4, "daemon returned unexpected mutation result"),
                ),
                own_domains_protocol::ResponseEnvelope {
                    result: Err(error), ..
                } => Err(protocol_error(error)),
            }
        }
        Err(error) => Err(client_error(error)),
    }
}

fn render_autostart(
    launch_on_login: bool,
    revision: u64,
    cli_enabled: bool,
    app_present: bool,
    dry_run: bool,
    json: bool,
) -> CommandOutput {
    let flag = if launch_on_login {
        "enabled"
    } else {
        "disabled"
    };
    let cli_entry = if cli_enabled { "enabled" } else { "disabled" };
    let app_entry = if app_present { "present" } else { "absent" };
    if json {
        return CommandOutput::success(format!(
            "{{\n  \"launchOnLogin\": {launch_on_login},\n  \"revision\": {revision},\n  \"cliEntry\": \"{cli_entry}\",\n  \"appEntry\": \"{app_entry}\",\n  \"dryRun\": {dry_run}\n}}\n"
        ));
    }
    let prefix = if dry_run { "dry run: " } else { "" };
    CommandOutput::success(format!(
        "{prefix}launchOnLogin: {flag} (revision {revision})\n{prefix}cli entry ({}): {cli_entry}\n{prefix}app entry ({}): {app_entry}\n",
        crate::platform::autostart::CLI_LOGIN_LABEL,
        crate::platform::autostart::APP_LOGIN_ITEM_NAME,
    ))
}

fn render_preview(preview: &SetupPreview) -> String {
    preview
        .actions
        .iter()
        .map(|action| format!("{} {}", action.kind, action.path.display()))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

fn render_apply(result: &SetupApplyResult) -> String {
    result
        .written
        .iter()
        .map(|path| format!("written {}", path.display()))
        .chain(
            result
                .unchanged
                .iter()
                .map(|path| format!("unchanged {}", path.display())),
        )
        .chain(
            result
                .warnings
                .iter()
                .map(|warning| format!("warning {warning}")),
        )
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

fn setup_failure(error: SetupFailure) -> CommandOutput {
    if error.unresolved.is_empty() {
        CommandOutput::error(error.exit_code, error.message)
    } else {
        CommandOutput::error(
            error.exit_code,
            format!(
                "{}; unresolved: {}",
                error.message,
                error.unresolved.join(", ")
            ),
        )
    }
}

fn execute_setup(
    apply: bool,
    state_directory: &Path,
    lan_address: &str,
    interface: &str,
) -> CommandOutput {
    if !cfg!(target_os = "macos") && !cfg!(target_os = "windows") && !cfg!(target_os = "linux") {
        return CommandOutput::error(3, "macOS host setup is unsupported on this platform");
    }
    #[cfg(target_os = "windows")]
    if apply && !crate::platform::windows::is_elevated() {
        return CommandOutput::error(2, "setup must run from an elevated prompt");
    }
    #[cfg(target_os = "linux")]
    if apply && !crate::platform::linux::is_root() {
        return CommandOutput::error(2, "setup must run as root through sudo");
    }
    #[cfg(target_os = "macos")]
    let (_, identity) = match setup_user(apply) {
        Ok(user) => user,
        Err(error) => return CommandOutput::error(2, error),
    };
    #[cfg(target_os = "macos")]
    if apply && identity.is_none() {
        return CommandOutput::error(2, "setup must run as root through sudo");
    }
    let request = SetupRequest {
        state_directory: state_directory.to_path_buf(),
        lan_address: lan_address.to_string(),
        interface: interface.to_string(),
    };
    let installer = host_installer(state_directory);
    if !apply {
        return match installer.preview_setup(&request) {
            Ok(preview) => CommandOutput::success(render_preview(&preview)),
            Err(error) => setup_failure(error),
        };
    }
    match installer.apply_setup(&request) {
        Ok(result) => CommandOutput::success(render_apply(&result)),
        Err(error) => setup_failure(error),
    }
}

fn execute_uninstall(apply: bool, purge: bool, state_directory: &Path) -> CommandOutput {
    if !cfg!(target_os = "macos") && !cfg!(target_os = "windows") && !cfg!(target_os = "linux") {
        return CommandOutput::error(3, "macOS host uninstall is unsupported on this platform");
    }
    if purge && !apply {
        return CommandOutput::error(2, "uninstall --purge cannot run with --dry-run");
    }
    #[cfg(target_os = "windows")]
    if apply && !crate::platform::windows::is_elevated() {
        return CommandOutput::error(2, "uninstall must run from an elevated prompt");
    }
    #[cfg(target_os = "linux")]
    if apply && !crate::platform::linux::is_root() {
        return CommandOutput::error(2, "uninstall must run as root through sudo");
    }
    #[cfg(target_os = "macos")]
    let (_, identity) = match setup_user(apply) {
        Ok(user) => user,
        Err(error) => return CommandOutput::error(2, error),
    };
    #[cfg(target_os = "macos")]
    if apply && identity.is_none() {
        return CommandOutput::error(2, "uninstall must run as root through sudo");
    }
    let request = UninstallRequest {
        state_directory: state_directory.to_path_buf(),
        purge,
    };
    let installer = host_installer(state_directory);
    if !apply {
        return match installer.preview_uninstall(&request) {
            Ok(preview) => CommandOutput::success(render_preview(&preview)),
            Err(error) => setup_failure(error),
        };
    }
    match installer.apply_uninstall(&request) {
        Ok(result) => CommandOutput::success(render_apply(&result)),
        Err(error) => setup_failure(error),
    }
}

fn run_live(client: &Client, command: &CliCommand, json: bool) -> CommandOutput {
    let protocol = match to_protocol(command, client) {
        Ok(command) => command,
        Err(output) => return output,
    };
    match client.request(protocol) {
        Ok(result) => render(result, json, None),
        Err(error) => client_error(error),
    }
}

/// Root diagnoses in-process; everyone else asks the daemon so the
/// live runtime status stays attached to the report.
fn doctor_prefers_in_process(euid: u32) -> bool {
    euid == 0
}

fn current_euid() -> u32 {
    #[cfg(unix)]
    // SAFETY: geteuid takes no arguments and always succeeds.
    unsafe {
        libc::geteuid()
    }
    #[cfg(not(unix))]
    1000
}

/// Offline doctor: no daemon is reachable, so run the platform backend's
/// `diagnose` in-process over the state dir. Mirrors the live
/// `Command::Doctor` handler, which calls the same backend method.
fn offline_diagnostics(state_dir: &Path) -> Result<Vec<Diagnostic>, CommandOutput> {
    let backend = runtime_backend(state_dir, None, None, false).map_err(|error| {
        CommandOutput::error(4, format!("unable to load the platform backend: {error}"))
    })?;
    let settings = SettingsStore::new(state_dir)
        .load()
        .unwrap_or_else(|_| Settings::default());
    backend
        .diagnose(&settings)
        .map_err(|error| CommandOutput::error(4, format!("diagnose failed: {error}")))
}

fn run_offline(
    cli: &Cli,
    state_dir: &Path,
    endpoint: &own_domains_protocol::Endpoint,
) -> CommandOutput {
    match &cli.command {
        CliCommand::Start => start_daemon(cli, state_dir, endpoint),
        CliCommand::Stop | CliCommand::Status => CommandOutput::success(if cli.json {
            "{\"runtimeStatus\":\"stopped\"}\n".into()
        } else {
            "stopped\n".into()
        }),
        CliCommand::List => {
            let service = DomainService::new(SettingsStore::new(state_dir));
            match service.list() {
                Ok(settings) => render(
                    CommandResult::Settings(settings),
                    cli.json,
                    Some("runtime stopped"),
                ),
                Err(error) => CommandOutput::error(4, error),
            }
        }
        CliCommand::Doctor => match offline_diagnostics(state_dir) {
            Ok(items) => render(CommandResult::Diagnostics(items), cli.json, None),
            Err(error) => error,
        },
        mutation => {
            let _lock = match ProcessLock::acquire(state_dir) {
                Ok(lock) => lock,
                Err(error) => return CommandOutput::error(4, error),
            };
            let state = DaemonState::new(
                DomainService::new(SettingsStore::new(state_dir)),
                Arc::new(UnavailableRuntimeBackend),
            );
            let command = match to_offline_protocol(mutation, &state) {
                Ok(command) => command,
                Err(output) => return output,
            };
            let response = state.handle(own_domains_protocol::RequestEnvelope {
                protocol_version: own_domains_protocol::PROTOCOL_VERSION,
                request_id: "offline".into(),
                command,
            });
            match response.result {
                Ok(result) => render(result, cli.json, Some("saved; runtime stopped")),
                Err(error) => protocol_error(error),
            }
        }
    }
}

fn to_protocol(command: &CliCommand, client: &Client) -> Result<Command, CommandOutput> {
    match command {
        CliCommand::Start => Ok(Command::Start),
        CliCommand::Stop => Ok(Command::Stop),
        CliCommand::Status => Ok(Command::Snapshot),
        CliCommand::List => Ok(Command::List),
        CliCommand::Doctor => Ok(Command::Doctor),
        CliCommand::Add {
            hostname,
            port,
            revision,
            https,
        } => Ok(Command::Create {
            input: MappingInput {
                id: None,
                hostname: hostname.clone(),
                upstream_port: *port,
                tls: *https,
                enabled: true,
            },
            expected_revision: *revision,
        }),
        other => {
            let settings = match client.request(Command::List) {
                Ok(CommandResult::Settings(settings)) => settings,
                Ok(_) => {
                    return Err(CommandOutput::error(
                        4,
                        "daemon returned unexpected list result",
                    ));
                }
                Err(error) => return Err(client_error(error)),
            };
            mutation_for_existing(other, &settings)
        }
    }
}

fn to_offline_protocol(
    command: &CliCommand,
    state: &DaemonState,
) -> Result<Command, CommandOutput> {
    if let CliCommand::Add {
        hostname,
        port,
        revision,
        https,
    } = command
    {
        return Ok(Command::Create {
            input: MappingInput {
                id: None,
                hostname: hostname.clone(),
                upstream_port: *port,
                tls: *https,
                enabled: true,
            },
            expected_revision: *revision,
        });
    }
    let settings = state.snapshot().map_err(protocol_error)?.settings;
    mutation_for_existing(command, &settings)
}

fn mutation_for_existing(
    command: &CliCommand,
    settings: &own_domains_core::Settings,
) -> Result<Command, CommandOutput> {
    let (hostname, revision) = match command {
        CliCommand::Edit {
            hostname, revision, ..
        }
        | CliCommand::Enable { hostname, revision }
        | CliCommand::Disable { hostname, revision }
        | CliCommand::Remove { hostname, revision } => (hostname, *revision),
        _ => return Err(CommandOutput::error(4, "not a mutation")),
    };
    let mapping = settings
        .mappings
        .iter()
        .find(|item| item.hostname == *hostname || item.id == *hostname)
        .ok_or_else(|| CommandOutput::error(2, format!("domain mapping not found: {hostname}")))?;
    match command {
        CliCommand::Edit { port, https, .. } => Ok(Command::Update {
            id: mapping.id.clone(),
            patch: MappingPatch {
                hostname: None,
                upstream_port: *port,
                tls: *https,
                enabled: None,
            },
            expected_revision: revision,
        }),
        CliCommand::Enable { .. } => Ok(Command::Update {
            id: mapping.id.clone(),
            patch: MappingPatch {
                enabled: Some(true),
                ..Default::default()
            },
            expected_revision: revision,
        }),
        CliCommand::Disable { .. } => Ok(Command::Update {
            id: mapping.id.clone(),
            patch: MappingPatch {
                enabled: Some(false),
                ..Default::default()
            },
            expected_revision: revision,
        }),
        CliCommand::Remove { .. } => Ok(Command::Remove {
            id: mapping.id.clone(),
            expected_revision: revision,
        }),
        _ => unreachable!(),
    }
}

fn start_daemon(
    cli: &Cli,
    state_dir: &Path,
    endpoint: &own_domains_protocol::Endpoint,
) -> CommandOutput {
    let executable = crate::platform::daemon_executable();
    // Same budget as an already-running daemon: Start waits for sidecar
    // readiness inside the daemon, which exceeds the generic 30 s launch
    // timeout on cold boots.
    match connect_or_launch(state_dir, endpoint, &executable, Duration::from_secs(120)) {
        Ok(client) => match client.request(Command::Start) {
            Ok(result) => render(result, cli.json, None),
            Err(error) => client_error(error),
        },
        Err(LifecycleError::Client(error)) => client_error(error),
        Err(error) => CommandOutput::error(4, error),
    }
}

fn render(result: CommandResult, json: bool, note: Option<&str>) -> CommandOutput {
    if let CommandResult::Mutation(mutation) = &result
        && let Some(apply) = &mutation.apply
        && apply.status == ApplyStatus::Error
    {
        let stdout = if json {
            match serde_json::to_string(&result) {
                Ok(value) => format!("{value}\n"),
                Err(error) => return CommandOutput::error(4, error),
            }
        } else {
            format!(
                "revision {}: saved; runtime degraded\n",
                mutation.settings.revision
            )
        };
        return CommandOutput {
            exit_code: 5,
            stdout,
            stderr: format!(
                "{}\n",
                apply
                    .message
                    .as_deref()
                    .unwrap_or("runtime failed to apply the saved configuration")
            ),
        };
    }
    if json {
        return match serde_json::to_string(&result) {
            Ok(value) => CommandOutput::success(format!("{value}\n")),
            Err(error) => CommandOutput::error(4, error),
        };
    }
    let text = match result {
        CommandResult::Settings(settings) => {
            if let Some(note) = note {
                format!("revision {}: {note}", settings.revision)
            } else {
                settings
                    .mappings
                    .iter()
                    .map(|item| format!("{} -> {}", item.hostname, item.upstream_port))
                    .collect::<Vec<_>>()
                    .join("\n")
            }
        }
        CommandResult::Mutation(result) => {
            if let Some(note) = note {
                format!("revision {}: {note}", result.settings.revision)
            } else if let Some(apply) = result.apply {
                match apply.status {
                    ApplyStatus::Applied => {
                        format!("revision {}: applied", result.settings.revision)
                    }
                    ApplyStatus::Pending => {
                        format!(
                            "revision {}: saved; apply pending",
                            result.settings.revision
                        )
                    }
                    ApplyStatus::Error => unreachable!("error apply results return above"),
                }
            } else {
                format!("revision {}", result.settings.revision)
            }
        }
        CommandResult::Snapshot(snapshot) => format!(
            "{:?} (revision {})",
            snapshot.runtime_status, snapshot.settings.revision
        )
        .to_lowercase(),
        CommandResult::Runtime(status) => format!("{status:?}").to_lowercase(),
        CommandResult::Diagnostics(items) => {
            if items.is_empty() {
                "no diagnostics".into()
            } else {
                items
                    .into_iter()
                    .map(|item| item.message)
                    .collect::<Vec<_>>()
                    .join("\n")
            }
        }
        other => format!("{other:?}"),
    };
    CommandOutput::success(format!("{text}\n"))
}

fn client_error(error: ClientError) -> CommandOutput {
    match error {
        ClientError::Protocol(error) => protocol_error(error),
        ClientError::IncompatibleVersion { .. } => CommandOutput::error(4, error),
        _ => CommandOutput::error(4, error),
    }
}
fn protocol_error(error: ProtocolError) -> CommandOutput {
    let code = match error {
        ProtocolError::Validation { .. }
        | ProtocolError::NotFound { .. }
        | ProtocolError::DuplicateHostname { .. } => 2,
        ProtocolError::RevisionConflict { .. } => 3,
        ProtocolError::RuntimeUnavailable { .. } | ProtocolError::RuntimeFailure { .. } => 5,
        _ => 4,
    };
    CommandOutput::error(code, format!("{error:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_failure_preserves_the_input_exit_code() {
        let output = setup_failure(SetupFailure::new("invalid input").with_exit_code(2));
        assert_eq!(output.exit_code, 2);
        assert_eq!(output.stderr, "invalid input\n");
    }

    #[test]
    fn setup_failure_reports_unresolved_items_with_the_same_code() {
        let mut error = SetupFailure::new("host setup failed").with_exit_code(4);
        error.unresolved.push("/etc/pf.conf".into());
        let output = setup_failure(error);
        assert_eq!(output.exit_code, 4);
        assert_eq!(
            output.stderr,
            "host setup failed; unresolved: /etc/pf.conf\n"
        );
    }

    #[test]
    fn render_apply_lists_warnings_after_files() {
        let result = SetupApplyResult {
            written: vec![PathBuf::from("/etc/own-domains/nftables.conf")],
            unchanged: vec![PathBuf::from("/etc/own-domains/resolver.service")],
            backups: vec![],
            warnings: vec![
                "nftablesServiceConflict: unit file orders after nftables.service".into(),
            ],
        };
        assert_eq!(
            render_apply(&result),
            "written /etc/own-domains/nftables.conf\nunchanged /etc/own-domains/resolver.service\nwarning nftablesServiceConflict: unit file orders after nftables.service\n"
        );
    }

    #[test]
    fn render_apply_without_warnings_is_unchanged() {
        let result = SetupApplyResult {
            written: vec![],
            unchanged: vec![PathBuf::from("/etc/own-domains/nftables.conf")],
            backups: vec![],
            warnings: vec![],
        };
        assert_eq!(
            render_apply(&result),
            "unchanged /etc/own-domains/nftables.conf\n"
        );
    }

    #[test]
    fn root_doctor_diagnoses_in_process() {
        assert!(doctor_prefers_in_process(0));
        assert!(!doctor_prefers_in_process(501));
    }
}
