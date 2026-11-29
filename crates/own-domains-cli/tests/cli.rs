use own_domains_cli::{Cli, CliCommand, execute, validate_privileged_setup_identity};
#[cfg(unix)]
use own_domains_client::Client;
#[cfg(unix)]
use own_domains_core::{
    ApplyResult, ApplyStatus, Diagnostic, DomainService, Settings, SettingsStore,
};
#[cfg(unix)]
use own_domains_daemon::{DaemonState, IpcServer, RuntimeBackend, RuntimeError};
#[cfg(unix)]
use own_domains_protocol::Command;
#[cfg(unix)]
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};

#[cfg(unix)]
struct FailingReloadRuntime(AtomicUsize);

#[cfg(unix)]
impl RuntimeBackend for FailingReloadRuntime {
    fn apply(&self, settings: &Settings) -> Result<ApplyResult, RuntimeError> {
        if self.0.fetch_add(1, Ordering::SeqCst) == 0 {
            Ok(ApplyResult {
                desired_revision: settings.revision,
                applied_revision: settings.revision,
                status: ApplyStatus::Applied,
                message: None,
            })
        } else {
            Err(RuntimeError::Failure(
                "reload failed; check generated configuration".into(),
            ))
        }
    }

    fn stop(&self) -> Result<(), RuntimeError> {
        Ok(())
    }
    fn inspect(&self) -> Result<own_domains_protocol::RuntimeStatus, RuntimeError> {
        Ok(own_domains_protocol::RuntimeStatus::Running)
    }
    fn diagnose(&self, _settings: &Settings) -> Result<Vec<Diagnostic>, RuntimeError> {
        Ok(vec![])
    }
}

#[test]
fn parses_complete_command_surface() {
    for command in ["start", "stop", "status", "list", "doctor"] {
        assert!(
            Cli::try_parse_from(["own-domains", command]).is_ok(),
            "{command}"
        );
    }
    let add = Cli::try_parse_from([
        "own-domains",
        "add",
        "shop.own",
        "--port",
        "3000",
        "--revision",
        "0",
        "--https",
    ])
    .unwrap();
    assert!(matches!(add.command, CliCommand::Add { https: true, .. }));
    for command in ["edit", "enable", "disable", "remove"] {
        let mut args = vec!["own-domains", command, "shop.own", "--revision", "0"];
        if command == "edit" {
            args.extend(["--port", "4000"]);
        }
        assert!(Cli::try_parse_from(args).is_ok(), "{command}");
    }
    let setup = Cli::try_parse_from([
        "own-domains",
        "setup",
        "--lan-address",
        "192.168.1.20",
        "--interface",
        "en0",
    ])
    .unwrap();
    assert!(matches!(
        setup.command,
        CliCommand::Setup { dry_run: false, .. }
    ));
    let setup_preview = Cli::try_parse_from([
        "own-domains",
        "setup",
        "--dry-run",
        "--lan-address",
        "192.168.1.20",
        "--interface",
        "en0",
    ])
    .unwrap();
    assert!(matches!(
        setup_preview.command,
        CliCommand::Setup { dry_run: true, .. }
    ));
    let uninstall = Cli::try_parse_from(["own-domains", "uninstall", "--purge"]).unwrap();
    assert!(matches!(
        uninstall.command,
        CliCommand::Uninstall {
            dry_run: false,
            purge: true
        }
    ));
    let uninstall_preview = Cli::try_parse_from(["own-domains", "uninstall", "--dry-run"]).unwrap();
    assert!(matches!(
        uninstall_preview.command,
        CliCommand::Uninstall {
            dry_run: true,
            purge: false
        }
    ));
    assert!(
        Cli::try_parse_from([
            "own-domains",
            "setup",
            "--apply",
            "--lan-address",
            "192.168.1.20",
            "--interface",
            "en0"
        ])
        .is_err()
    );
    assert!(Cli::try_parse_from(["own-domains", "uninstall", "--apply"]).is_err());
}

#[test]
fn state_dir_defaults_to_none_for_platform_resolution() {
    let bare = Cli::try_parse_from(["own-domains", "status"]).unwrap();
    assert_eq!(bare.state_dir, None);
    let explicit = Cli::try_parse_from([
        "own-domains",
        "--state-dir",
        #[cfg(windows)]
        r"C:\od-state",
        #[cfg(not(windows))]
        "/tmp/od-state",
        "status",
    ])
    .unwrap();
    assert!(explicit.state_dir.is_some());
}

#[test]
fn parser_rejects_missing_values_and_unknown_flags() {
    assert!(Cli::try_parse_from(["own-domains", "add", "shop.own", "--port", "3000"]).is_err());
    assert!(Cli::try_parse_from(["own-domains", "list", "--unknown"]).is_err());
    // `--interface` is required on macOS but optional elsewhere (see command.rs).
    #[cfg(target_os = "macos")]
    assert!(
        Cli::try_parse_from(["own-domains", "setup", "--lan-address", "192.168.1.20"]).is_err()
    );
    #[cfg(not(target_os = "macos"))]
    assert!(Cli::try_parse_from(["own-domains", "setup", "--lan-address", "192.168.1.20"]).is_ok());
    assert!(Cli::try_parse_from(["own-domains", "setup", "--interface", "en0"]).is_err());
    assert!(Cli::try_parse_from(["own-domains", "uninstall", "--unknown"]).is_err());
}

#[test]
fn privileged_setup_identity_requires_root_and_a_valid_sudo_target() {
    assert!(validate_privileged_setup_identity(true, 501, Some("kien"), Some("501")).is_err());
    assert!(validate_privileged_setup_identity(true, 0, None, Some("501")).is_err());
    assert!(validate_privileged_setup_identity(true, 0, Some("kien"), Some("root")).is_err());
    assert_eq!(
        validate_privileged_setup_identity(false, 501, None, None).unwrap(),
        None
    );
    assert_eq!(
        validate_privileged_setup_identity(true, 0, Some("kien"), Some("501"))
            .unwrap()
            .unwrap()
            .user_id,
        501
    );
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
#[test]
fn setup_and_uninstall_report_unsupported_platform_before_host_changes() {
    let setup = execute(
        Cli::try_parse_from([
            "own-domains",
            "setup",
            "--lan-address",
            "192.168.1.20",
            "--interface",
            "en0",
        ])
        .unwrap(),
    );
    let uninstall = execute(Cli::try_parse_from(["own-domains", "uninstall"]).unwrap());

    assert_eq!(setup.exit_code, 3);
    assert_eq!(uninstall.exit_code, 3);
    assert!(setup.stderr.contains("unsupported"));
    assert!(uninstall.stderr.contains("unsupported"));
}

#[test]
fn offline_status_and_mutation_are_truthful() {
    let state_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("target")
        .join(format!("od-cli-{}", &uuid::Uuid::new_v4().to_string()[..8]));
    let status = execute(
        Cli::try_parse_from([
            "own-domains",
            "--state-dir",
            state_dir.to_str().unwrap(),
            "status",
        ])
        .unwrap(),
    );
    assert_eq!(status.exit_code, 0);
    assert!(status.stdout.contains("stopped"));
    let add = execute(
        Cli::try_parse_from([
            "own-domains",
            "--state-dir",
            state_dir.to_str().unwrap(),
            "add",
            "shop.own",
            "--port",
            "3000",
            "--revision",
            "0",
        ])
        .unwrap(),
    );
    assert_eq!(add.exit_code, 0);
    assert!(add.stdout.contains("saved; runtime stopped"));
}

#[test]
#[cfg(unix)]
fn live_saved_but_unapplied_mutation_has_distinct_exit_and_output() {
    let state_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("target")
        .join(format!(
            "od-cli-live-{}",
            &uuid::Uuid::new_v4().to_string()[..8]
        ));
    let socket = state_dir.join("daemon.sock");
    let state = Arc::new(DaemonState::new(
        DomainService::new(SettingsStore::new(&state_dir)),
        Arc::new(FailingReloadRuntime(AtomicUsize::new(0))),
    ));
    let server =
        IpcServer::bind(&own_domains_protocol::Endpoint::unix(socket.clone()), state).unwrap();
    let runner = thread::spawn(move || server.run().unwrap());
    let client = Client::connect(&own_domains_protocol::Endpoint::unix(socket.clone())).unwrap();
    client.request(Command::Start).unwrap();

    let add = execute(
        Cli::try_parse_from([
            "own-domains",
            "--state-dir",
            state_dir.to_str().unwrap(),
            "--socket",
            socket.to_str().unwrap(),
            "add",
            "shop.own",
            "--port",
            "3000",
            "--revision",
            "0",
        ])
        .unwrap(),
    );

    assert_eq!(add.exit_code, 5);
    assert!(add.stdout.contains("revision 1"));
    assert!(
        add.stderr
            .contains("reload failed; check generated configuration")
    );

    let enable = execute(
        Cli::try_parse_from([
            "own-domains",
            "--state-dir",
            state_dir.to_str().unwrap(),
            "--socket",
            socket.to_str().unwrap(),
            "--json",
            "enable",
            "shop.own",
            "--revision",
            "1",
        ])
        .unwrap(),
    );
    assert_eq!(enable.exit_code, 5);
    let json: serde_json::Value = serde_json::from_str(&enable.stdout).unwrap();
    assert_eq!(json["type"], "mutation");
    assert_eq!(json["payload"]["settings"]["revision"], 2);
    assert_eq!(json["payload"]["apply"]["status"], "error");
    assert_eq!(json["payload"]["apply"]["appliedRevision"], 0);
    client.request(Command::Stop).unwrap();
    runner.join().unwrap();
}

fn fresh_state_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("od-cli-doctor-{tag}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Stage a minimal sidecar manifest beside the test executable, mirroring
/// the installed bundle layout (`<exe-dir>/sidecars/manifest.json`,
/// the factory's fallback name). Without it the platform backend cannot
/// even construct, on any platform.
fn stage_test_manifest() {
    let exe = std::env::current_exe().unwrap();
    let dir = exe.parent().unwrap().join("sidecars");
    std::fs::create_dir_all(&dir).unwrap();
    let digest = "aa".repeat(32);
    let manifest = format!(
        "{{\"schemaVersion\":1,\"coredns\":{{\"version\":\"1.14.7\",\"sha256\":\"{digest}\"}},\"caddy\":{{\"version\":\"2.11.7\",\"sha256\":\"{digest}\"}}}}"
    );
    std::fs::write(dir.join("manifest.json"), manifest).unwrap();
}

#[test]
fn offline_doctor_runs_live_diagnostics() {
    stage_test_manifest();
    // No daemon socket under a fresh state dir, so this exercises the
    // offline path. The stub reports "no active services"; the live
    // backend must report real diagnostics instead (no manifest here).
    let state = fresh_state_dir("text");
    let cli = Cli::try_parse_from([
        "own-domains",
        "--state-dir",
        state.to_str().unwrap(),
        "doctor",
    ])
    .unwrap();
    let output = execute(cli);
    assert_eq!(output.exit_code, 0, "stderr: {}", output.stderr);
    assert!(
        !output.stdout.contains("no active services"),
        "offline doctor used the stub: {:?}",
        output.stdout
    );
    assert!(!output.stdout.trim().is_empty(), "empty diagnostics");
}

#[test]
fn offline_doctor_json_reports_diagnostics_array() {
    stage_test_manifest();
    let state = fresh_state_dir("json");
    let cli = Cli::try_parse_from([
        "own-domains",
        "--state-dir",
        state.to_str().unwrap(),
        "--json",
        "doctor",
    ])
    .unwrap();
    let output = execute(cli);
    assert_eq!(output.exit_code, 0, "stderr: {}", output.stderr);
    assert!(
        !output.stdout.contains("\"diagnostics\":[]"),
        "offline doctor used the stub: {:?}",
        output.stdout
    );
    assert!(
        output.stdout.to_lowercase().contains("diagnostic"),
        "{:?}",
        output.stdout
    );
}

#[test]
fn autostart_parses_enable_disable_status_with_dry_run() {
    for action in ["enable", "disable", "status"] {
        let cli = Cli::try_parse_from(["own-domains", "autostart", action]).unwrap();
        assert!(
            matches!(cli.command, CliCommand::Autostart { .. }),
            "{action}"
        );
    }
    let preview = Cli::try_parse_from(["own-domains", "autostart", "--dry-run", "enable"]).unwrap();
    assert!(matches!(
        preview.command,
        CliCommand::Autostart { dry_run: true, .. }
    ));
}

#[cfg(unix)]
static AUTOSTART_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(unix)]
fn with_temp_home(label: &str, run: impl FnOnce(&std::path::Path, &std::path::Path)) {
    let _guard = AUTOSTART_ENV_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let state = fresh_state_dir(label);
    let home = std::env::temp_dir().join(format!("od-cli-home-{label}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&home).unwrap();
    let previous_home = std::env::var_os("HOME");
    let previous_xdg = std::env::var_os("XDG_CONFIG_HOME");
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("XDG_CONFIG_HOME", home.join(".config"));
    }
    run(&state, &home);
    unsafe {
        match previous_home {
            Some(value) => std::env::set_var("HOME", value),
            None => std::env::remove_var("HOME"),
        }
        match previous_xdg {
            Some(value) => std::env::set_var("XDG_CONFIG_HOME", value),
            None => std::env::remove_var("XDG_CONFIG_HOME"),
        }
    }
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(home).unwrap();
}

#[cfg(unix)]
#[test]
fn autostart_status_offline_reports_flag_and_both_entries() {
    with_temp_home("status", |state, _home| {
        let output = execute(
            Cli::try_parse_from([
                "own-domains",
                "--state-dir",
                state.to_str().unwrap(),
                "autostart",
                "status",
            ])
            .unwrap(),
        );
        assert_eq!(output.exit_code, 0, "stderr: {}", output.stderr);
        assert!(
            output.stdout.contains("launchOnLogin: disabled"),
            "{:?}",
            output.stdout
        );
        assert!(
            output.stdout.contains("cli entry") && output.stdout.contains("disabled"),
            "{:?}",
            output.stdout
        );
        assert!(
            output.stdout.contains("app entry") && output.stdout.contains("absent"),
            "{:?}",
            output.stdout
        );
    });
}

#[cfg(unix)]
#[test]
fn autostart_enable_dry_run_changes_nothing() {
    with_temp_home("dry-run", |state, _home| {
        let before = SettingsStore::new(state).load().unwrap();
        let output = execute(
            Cli::try_parse_from([
                "own-domains",
                "--state-dir",
                state.to_str().unwrap(),
                "autostart",
                "--dry-run",
                "enable",
            ])
            .unwrap(),
        );
        assert_eq!(output.exit_code, 0, "stderr: {}", output.stderr);
        assert!(output.stdout.contains("dry run"), "{:?}", output.stdout);
        let after = SettingsStore::new(state).load().unwrap();
        assert_eq!(before, after);
    });
}
