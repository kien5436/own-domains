#[cfg(not(target_os = "macos"))]
use crate::lifecycle::about_menu_label;
use crate::{
    autostart::{is_autostart_launch, start_hidden, toggle_target},
    bridge::{BridgeError, DesktopBridge, DesktopPaths},
    lifecycle::{
        ABOUT_MENU_ID, AUTOSTART_MENU_ID, AUTOSTART_MENU_LABEL, DesktopLifecycle, LifecycleBackend,
        QUIT_MENU_ID, ROUTING_CHANGED_EVENT, ROUTING_MENU_ID, SHOW_ABOUT_EVENT, SHOW_MENU_ID,
        START_ROUTING_LABEL, SocketChange, WindowActions, about_credits, app_version,
        handle_menu_action, handle_routing_action, is_routing_active, routing_label,
        socket_file_touched, tray_refresh_needed,
    },
    subscription::Subscriptions,
};
use notify::Watcher as _;
use std::sync::atomic::{AtomicBool, Ordering};

/// Only one socket follower at a time: modify noise can queue several
/// triggers while a follower is already blocked in its event loop.
static FOLLOWING: AtomicBool = AtomicBool::new(false);
use own_domains_client::{Client, ClientError, connect_or_launch, stop_and_wait};
use own_domains_protocol::{Command, CommandResult, Event, RuntimeStatus};
use serde::Serialize;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
#[cfg(target_os = "macos")]
use tauri::menu::{MenuBuilder, PredefinedMenuItem, SubmenuBuilder};
use tauri::{
    Emitter, Manager,
    menu::{AboutMetadata, CheckMenuItem, Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};
use tauri_plugin_autostart::ManagerExt as _;

// Runtime startup applies CoreDNS and Caddy configuration, which can take
// longer than the default IPC timeout on a cold start.
const START_TIMEOUT: Duration = Duration::from_secs(30);

struct DesktopState {
    paths: DesktopPaths,
    executable: PathBuf,
    subscriptions: Mutex<Subscriptions>,
    operation: Mutex<()>,
    last_error: Mutex<Option<BridgeError>>,
    routing_item: Mutex<Option<MenuItem<tauri::Wry>>>,
    routing_label: Mutex<String>,
    autostart_item: Mutex<Option<CheckMenuItem<tauri::Wry>>>,
}
#[derive(Clone)]
struct Host(tauri::AppHandle);
impl Host {
    fn report(&self, error: BridgeError) {
        *self
            .0
            .state::<DesktopState>()
            .last_error
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(error.clone());
        let _ = self.0.emit_to("main", "desktop-error", error);
        self.show();
    }
}
impl WindowActions for Host {
    fn show(&self) {
        if let Some(window) = self.0.get_webview_window("main") {
            let _ = window.show();
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
    }
    fn hide(&self) {
        if let Some(window) = self.0.get_webview_window("main") {
            let _ = window.hide();
        }
    }
    fn exit(&self) {
        self.0.exit(0);
    }
}
impl LifecycleBackend for Host {
    fn start(&self) -> Result<(), BridgeError> {
        let state = self.0.state::<DesktopState>();
        let _guard = state.operation.lock().unwrap_or_else(|p| p.into_inner());
        let client = connect_or_launch(
            &state.paths.state_dir,
            &state.paths.endpoint,
            &state.executable,
            START_TIMEOUT,
        )
        .map_err(lifecycle_error)?;
        client.request(Command::Start)?;
        *state.last_error.lock().unwrap_or_else(|p| p.into_inner()) = None;
        Ok(())
    }
    fn stop(&self) -> Result<(), BridgeError> {
        let state = self.0.state::<DesktopState>();
        let _guard = state.operation.lock().unwrap_or_else(|p| p.into_inner());
        match Client::connect(&state.paths.endpoint) {
            Ok(client) => stop_and_wait(&client, &state.paths.endpoint, Duration::from_secs(5))
                .map_err(lifecycle_error)?,
            Err(ClientError::DaemonUnavailable { source, .. })
                if state.paths.endpoint.is_absent_error(&source) => {}
            Err(error) => return Err(error.into()),
        }
        state
            .subscriptions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear()?;
        Ok(())
    }
}
fn lifecycle_error(error: own_domains_client::LifecycleError) -> BridgeError {
    match error {
        own_domains_client::LifecycleError::Client(error) => error.into(),
        other => BridgeError::Transport {
            message: other.to_string(),
        },
    }
}

fn probe_runtime_status(app: &tauri::AppHandle) -> RuntimeStatus {
    let endpoint = app.state::<DesktopState>().paths.endpoint.clone();
    let Ok(bridge) = DesktopBridge::connect(&endpoint) else {
        return RuntimeStatus::Stopped;
    };
    match bridge.request(Command::Snapshot) {
        Ok(CommandResult::Snapshot(snapshot)) => snapshot.runtime_status,
        _ => RuntimeStatus::Stopped,
    }
}

fn refresh_routing_menu(app: &tauri::AppHandle, status: &RuntimeStatus) {
    let state = app.state::<DesktopState>();
    let label = routing_label(status);
    let mut current = state
        .routing_label
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !tray_refresh_needed(&current, status) {
        return;
    }
    if let Some(item) = state
        .routing_item
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        && item.set_text(label).is_ok()
    {
        *current = label.to_owned();
    }
}

fn refresh_routing_label(app: &tauri::AppHandle) {
    let status = probe_runtime_status(app);
    refresh_routing_menu(app, &status);
}

/// Reconciles the tray checkmark with the live OS login-item state.
fn refresh_autostart_menu(app: &tauri::AppHandle) {
    let enabled = app.autolaunch().is_enabled().unwrap_or(false);
    if let Some(item) = app
        .state::<DesktopState>()
        .autostart_item
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
    {
        let _ = item.set_checked(enabled);
    }
}

/// Persists the daemon `launchOnLogin` flag so the tray toggle and the
/// Settings switch never disagree.
fn set_launch_flag(app: &tauri::AppHandle, enabled: bool) -> Result<(), BridgeError> {
    let endpoint = app.state::<DesktopState>().paths.endpoint.clone();
    let bridge = DesktopBridge::connect(&endpoint)?;
    let revision = match bridge.request(Command::Snapshot)? {
        CommandResult::Snapshot(snapshot) => snapshot.settings.revision,
        _ => {
            return Err(BridgeError::InvalidMessage {
                message: "Daemon returned an invalid snapshot".into(),
            });
        }
    };
    match bridge.request(Command::UpdateAutostart {
        enabled,
        expected_revision: revision,
    })? {
        CommandResult::Mutation(_) => Ok(()),
        _ => Err(BridgeError::InvalidMessage {
            message: "Daemon returned an invalid mutation result".into(),
        }),
    }
}

fn emit_routing_status(app: &tauri::AppHandle, status: &RuntimeStatus) {
    let _ = app.emit_to("main", ROUTING_CHANGED_EVENT, status);
    refresh_routing_menu(app, status);
}

/// Follows one daemon lifetime: live events until the socket dies, starting
/// from the subscription's guaranteed initial snapshot so nothing sent
/// between connect and subscribe is missed. Birth/death detection belongs to
/// the file watcher; the bounded rendezvous below only bridges the
/// bind-to-accept window of a starting daemon and always terminates.
fn follow_daemon_socket(app: &tauri::AppHandle) {
    if FOLLOWING.swap(true, Ordering::SeqCst) {
        return;
    }
    let endpoint = app.state::<DesktopState>().paths.endpoint.clone();
    let mut attempts = 0;
    let mut stream = loop {
        match DesktopBridge::connect(&endpoint)
            .and_then(|bridge| bridge.client.subscribe(None).map_err(BridgeError::from))
        {
            Ok(stream) => break stream,
            Err(_) if attempts < 100 => {
                attempts += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => {
                FOLLOWING.store(false, Ordering::SeqCst);
                emit_routing_status(app, &RuntimeStatus::Stopped);
                return;
            }
        }
    };
    loop {
        match stream.recv() {
            Ok(envelope) => {
                let status = match &envelope.event {
                    Event::RuntimeChanged { status } => Some(status.clone()),
                    Event::Snapshot(snapshot) => Some(snapshot.runtime_status.clone()),
                    Event::ResyncRequired { snapshot } => Some(snapshot.runtime_status.clone()),
                    _ => None,
                };
                if let Some(status) = status {
                    emit_routing_status(app, &status);
                }
            }
            Err(_) => {
                FOLLOWING.store(false, Ordering::SeqCst);
                emit_routing_status(app, &RuntimeStatus::Stopped);
                return;
            }
        }
    }
}

fn socket_watch_target(app: &tauri::AppHandle) -> Option<(PathBuf, std::ffi::OsString)> {
    match &app.state::<DesktopState>().paths.endpoint {
        own_domains_protocol::Endpoint::Unix(path) => Some((
            path.parent()?.to_path_buf(),
            path.file_name()?.to_os_string(),
        )),
        _ => None,
    }
}

/// Event-driven sync for changes made outside the desktop app: the daemon
/// creates its socket on bind and removes it on exit, so watching the state
/// dir surfaces CLI start/stop with no polling. Named-pipe platforms keep the
/// existing action-driven refresh only.
fn supervise_daemon_socket(app: &tauri::AppHandle) {
    let Some((dir, name)) = socket_watch_target(app) else {
        return;
    };
    let handle = app.clone();
    if let Err(error) = std::thread::Builder::new()
        .name("daemon-socket-watch".into())
        .spawn(move || {
            let (events_tx, events_rx) = std::sync::mpsc::channel();
            let mut watcher = match notify::recommended_watcher(
                move |result: Result<notify::Event, notify::Error>| {
                    let _ = events_tx.send(result);
                },
            ) {
                Ok(watcher) => watcher,
                Err(error) => {
                    eprintln!("daemon socket watch failed: {error}");
                    return;
                }
            };
            if let Err(error) = watcher.watch(&dir, notify::RecursiveMode::NonRecursive) {
                eprintln!("daemon socket watch failed: {error}");
                return;
            }
            // A daemon may already run (CLI-started before this launch).
            follow_daemon_socket(&handle);
            while let Ok(result) = events_rx.recv() {
                let Ok(event) = result else {
                    // Overflow or backend error: reconcile once instead of
                    // assuming the current state is still valid.
                    follow_daemon_socket(&handle);
                    continue;
                };
                let change = if event.kind.is_create() {
                    SocketChange::Created
                } else if event.kind.is_remove() {
                    SocketChange::Removed
                } else if event.kind.is_modify() {
                    SocketChange::Modified
                } else {
                    SocketChange::Other
                };
                if socket_file_touched(&event.paths, &name, change) {
                    follow_daemon_socket(&handle);
                }
            }
        })
    {
        eprintln!("daemon socket watch failed: {error}");
    }
}

fn dispatch_autostart_toggle(app: &tauri::AppHandle) {
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let host = Host(handle.clone());
        // Reconcile against the live OS state so a stale checkmark
        // self-heals instead of flipping blindly.
        let target = toggle_target(handle.autolaunch().is_enabled().unwrap_or(false));
        // Daemon first: same order as the Settings switch, so a stale
        // revision surfaces before the OS login item changes.
        if let Err(error) = set_launch_flag(&handle, target) {
            host.report(error);
            refresh_autostart_menu(&handle);
            return;
        }
        let outcome = if target {
            handle.autolaunch().enable()
        } else {
            handle.autolaunch().disable()
        };
        if let Err(error) = outcome {
            host.report(BridgeError::Transport {
                message: error.to_string(),
            });
        }
        refresh_autostart_menu(&handle);
    });
}
fn dispatch_routing_toggle(app: &tauri::AppHandle) {
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let host = Host(handle.clone());
        let active = is_routing_active(&probe_runtime_status(&handle));
        if let Err(error) = handle_routing_action(host.clone(), active) {
            host.report(error);
            refresh_routing_label(&handle);
            return;
        }
        let status = probe_runtime_status(&handle);
        let _ = handle.emit_to("main", ROUTING_CHANGED_EVENT, &status);
        refresh_routing_menu(&handle, &status);
    });
}
fn dispatch_menu_action(app: &tauri::AppHandle, id: &str) {
    let host = Host(app.clone());
    if id == ABOUT_MENU_ID {
        let _ = app.emit_to("main", SHOW_ABOUT_EVENT, ());
        host.show();

        return;
    }
    if id == ROUTING_MENU_ID {
        dispatch_routing_toggle(app);
        return;
    }
    if id == AUTOSTART_MENU_ID {
        dispatch_autostart_toggle(app);
        return;
    }
    let backend = host.clone();
    let window = host.clone();
    let id = id.to_string();
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(Err(error)) = handle_menu_action(&id, backend, window) {
            host.report(error);
        }
    });
}
fn require_main(window: &tauri::WebviewWindow) -> Result<(), BridgeError> {
    if window.label() != "main" {
        return Err(BridgeError::InvalidMessage {
            message: "Only the main window can manage the daemon".into(),
        });
    }
    Ok(())
}
async fn blocking<T: Send + 'static>(
    operation: impl FnOnce() -> Result<T, BridgeError> + Send + 'static,
) -> Result<T, BridgeError> {
    tauri::async_runtime::spawn_blocking(operation)
        .await
        .map_err(|error| BridgeError::Transport {
            message: error.to_string(),
        })?
}
#[tauri::command]
async fn daemon_request(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    command: Command,
) -> Result<CommandResult, BridgeError> {
    require_main(&window)?;
    if matches!(command, Command::Start | Command::Stop) {
        return Err(BridgeError::InvalidMessage {
            message: "Use the desktop lifecycle commands for start and quit".into(),
        });
    }
    blocking(move || {
        DesktopBridge::connect(&app.state::<DesktopState>().paths.endpoint)?.request(command)
    })
    .await
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct EventMessage {
    subscription_id: u64,
    envelope: own_domains_protocol::EventEnvelope,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DisconnectedMessage {
    subscription_id: u64,
    error: BridgeError,
}
#[tauri::command]
async fn daemon_subscribe(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    after_sequence: Option<u64>,
) -> Result<u64, BridgeError> {
    require_main(&window)?;
    blocking(move || {
        let state = app.state::<DesktopState>();
        let bridge = DesktopBridge::connect(&state.paths.endpoint)?;
        let emitter = app.clone();
        let sink: Arc<
            dyn Fn(u64, Result<own_domains_protocol::EventEnvelope, BridgeError>) + Send + Sync,
        > = Arc::new(move |subscription_id, event| {
            if let Ok(envelope) = &event
                && let Event::RuntimeChanged { status } = &envelope.event
            {
                refresh_routing_menu(&emitter, status);
            }
            match event {
                Ok(envelope) => {
                    let _ = emitter.emit_to(
                        "main",
                        "daemon-event",
                        EventMessage {
                            subscription_id,
                            envelope,
                        },
                    );
                }
                Err(error) => {
                    let _ = emitter.emit_to(
                        "main",
                        "daemon-disconnected",
                        DisconnectedMessage {
                            subscription_id,
                            error,
                        },
                    );
                }
            }
        });
        state
            .subscriptions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .replace(&bridge, after_sequence, sink)
    })
    .await
}
#[tauri::command]
async fn daemon_unsubscribe(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    subscription_id: u64,
) -> Result<(), BridgeError> {
    require_main(&window)?;
    blocking(move || {
        app.state::<DesktopState>()
            .subscriptions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(subscription_id)
    })
    .await
}
#[tauri::command]
async fn daemon_start(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
) -> Result<(), BridgeError> {
    require_main(&window)?;
    let result = blocking(move || Host(app).start()).await;
    if result.is_ok() {
        refresh_routing_menu(window.app_handle(), &RuntimeStatus::Running);
    }
    result
}
#[tauri::command]
async fn daemon_stop(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
) -> Result<(), BridgeError> {
    require_main(&window)?;
    let result = blocking(move || Host(app).stop()).await;
    if result.is_ok() {
        refresh_routing_menu(window.app_handle(), &RuntimeStatus::Stopped);
    }
    result
}
#[tauri::command]
async fn desktop_sync_tray(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    status: RuntimeStatus,
) -> Result<(), BridgeError> {
    require_main(&window)?;
    refresh_routing_menu(&app, &status);
    Ok(())
}
#[tauri::command]
async fn desktop_autostart_get(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
) -> Result<bool, BridgeError> {
    require_main(&window)?;
    blocking(move || {
        app.autolaunch()
            .is_enabled()
            .map_err(|error| BridgeError::Transport {
                message: error.to_string(),
            })
    })
    .await
}
#[tauri::command]
async fn desktop_autostart_set(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    enabled: bool,
) -> Result<(), BridgeError> {
    require_main(&window)?;
    let result = blocking(move || {
        let autostart = app.autolaunch();
        let result = if enabled {
            autostart.enable()
        } else {
            autostart.disable()
        };
        result.map_err(|error| BridgeError::Transport {
            message: error.to_string(),
        })
    })
    .await;
    if result.is_ok() {
        refresh_autostart_menu(window.app_handle());
    }
    result
}
#[tauri::command]
async fn desktop_quit(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
) -> Result<(), BridgeError> {
    require_main(&window)?;
    blocking(move || {
        let host = Host(app);
        DesktopLifecycle::new(host.clone(), host).quit()
    })
    .await
}
#[tauri::command]
fn desktop_error(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
) -> Result<Option<BridgeError>, BridgeError> {
    require_main(&window)?;
    Ok(app
        .state::<DesktopState>()
        .last_error
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone())
}
fn configuration() -> Result<(DesktopPaths, PathBuf, bool), String> {
    let mut state_dir = std::env::var_os("OWN_DOMAINS_STATE_DIR").map(PathBuf::from);
    let mut socket = None;
    let mut pipe = None;
    let mut autostart_launch = is_autostart_launch(std::env::args().collect::<Vec<_>>().iter());
    let mut args = std::env::args().skip(1);
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--state-dir" => {
                state_dir = Some(PathBuf::from(
                    args.next().ok_or("--state-dir requires a path")?,
                ))
            }
            "--socket" => {
                socket = Some(PathBuf::from(
                    args.next().ok_or("--socket requires a path")?,
                ))
            }
            "--pipe" => pipe = Some(args.next().ok_or("--pipe requires a name")?),
            "--autostart" | "--autostart-hidden" => autostart_launch = true,
            other => return Err(format!("unknown desktop argument: {other}")),
        }
    }
    // Bare GUI launch uses the platform default so no command is needed;
    // explicit flags and the environment override keep working, and a
    // missing base location still fails with the absolute-path error below.
    if state_dir.is_none() {
        state_dir = DesktopPaths::default_state_dir();
    }
    let paths = DesktopPaths::new(state_dir.as_deref(), socket.as_deref(), pipe.as_deref())
        .map_err(|error| format!("{error:?}"))?;
    let executable = match std::env::var_os("OWN_DOMAINS_DAEMON") {
        Some(path) => PathBuf::from(path),
        None => std::env::current_exe()
            .map_err(|error| error.to_string())?
            .with_file_name(format!(
                "own-domains-daemon{}",
                std::env::consts::EXE_SUFFIX
            )),
    };
    if !executable.is_absolute() {
        return Err("OWN_DOMAINS_DAEMON must be an absolute path".into());
    }
    Ok((paths, executable, autostart_launch))
}
pub fn run() {
    let (paths, executable, autostart_launch) = configuration().unwrap_or_else(|error| {
        eprintln!("{error}");
        std::process::exit(2);
    });
    let hidden = start_hidden(autostart_launch);
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .macos_launcher(tauri_plugin_autostart::MacosLauncher::LaunchAgent)
                .args(["--autostart"])
                .app_name(crate::autostart::APP_LOGIN_ITEM_NAME)
                .build(),
        )
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            Host(app.clone()).show();
        }))
        .manage(DesktopState {
            paths,
            executable,
            subscriptions: Mutex::new(Subscriptions::default()),
            operation: Mutex::new(()),
            last_error: Mutex::new(None),
            routing_item: Mutex::new(None),
            routing_label: Mutex::new(START_ROUTING_LABEL.to_owned()),
            autostart_item: Mutex::new(None),
        })
        .invoke_handler(tauri::generate_handler![
            daemon_request,
            daemon_subscribe,
            daemon_unsubscribe,
            daemon_start,
            daemon_stop,
            desktop_quit,
            desktop_sync_tray,
            desktop_autostart_get,
            desktop_autostart_set,
            desktop_error
        ])
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let host = Host(window.app_handle().clone());
                DesktopLifecycle::new(host.clone(), host).close();
            }
        })
        .setup(move |app| {
            // Login-item launches start minimized to the tray: the window
            // stays hidden while routing still starts below.
            if hidden && let Some(window) = app.get_webview_window("main") {
                let _ = window.hide();
            }
            #[cfg(target_os = "macos")]
            {
                let quit = MenuItem::with_id(
                    app,
                    QUIT_MENU_ID,
                    "Quit Own Domains",
                    true,
                    Some("CmdOrCtrl+Q"),
                )?;
                let app_menu = SubmenuBuilder::new(app, "Own Domains")
                    .item(&PredefinedMenuItem::about(
                        app,
                        None,
                        Some(AboutMetadata {
                            version: Some(app_version().to_string()),
                            short_version: Some(String::new()),
                            credits: Some(about_credits()),
                            ..Default::default()
                        }),
                    )?)
                    .separator()
                    .item(&PredefinedMenuItem::hide(app, None)?)
                    .item(&PredefinedMenuItem::hide_others(app, None)?)
                    .item(&PredefinedMenuItem::show_all(app, None)?)
                    .separator()
                    .item(&quit)
                    .build()?;
                let edit_menu = SubmenuBuilder::new(app, "Edit")
                    .item(&PredefinedMenuItem::undo(app, None)?)
                    .item(&PredefinedMenuItem::redo(app, None)?)
                    .separator()
                    .item(&PredefinedMenuItem::cut(app, None)?)
                    .item(&PredefinedMenuItem::copy(app, None)?)
                    .item(&PredefinedMenuItem::paste(app, None)?)
                    .item(&PredefinedMenuItem::select_all(app, None)?)
                    .build()?;
                app.set_menu(
                    MenuBuilder::new(app)
                        .items(&[&app_menu, &edit_menu])
                        .build()?,
                )?;
                app.on_menu_event(|app, event| dispatch_menu_action(app, event.id().as_ref()));
            }
            #[cfg(not(target_os = "macos"))]
            {
                let about =
                    MenuItem::with_id(app, ABOUT_MENU_ID, about_menu_label(), true, None::<&str>)?;
                app.set_menu(&Menu::with_items(app, &[&about])?)?;
                app.on_menu_event(|app, event| dispatch_menu_action(app, event.id().as_ref()));
            }
            let show =
                MenuItem::with_id(app, SHOW_MENU_ID, "Show Own Domains", true, None::<&str>)?;
            let routing = MenuItem::with_id(
                app,
                ROUTING_MENU_ID,
                START_ROUTING_LABEL,
                true,
                None::<&str>,
            )?;
            let quit = MenuItem::with_id(app, QUIT_MENU_ID, "Quit", true, None::<&str>)?;
            let autostart = CheckMenuItem::with_id(
                app,
                AUTOSTART_MENU_ID,
                AUTOSTART_MENU_LABEL,
                true,
                app.autolaunch().is_enabled().unwrap_or(false),
                None::<&str>,
            )?;
            let menu = Menu::with_items(app, &[&show, &routing, &autostart, &quit])?;
            *app.state::<DesktopState>()
                .routing_item
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(routing);
            *app.state::<DesktopState>()
                .autostart_item
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(autostart);
            // Bundled tray icon, pre-decoded from icons/32x32.png (see
            // icons/README.md): Tauri 2.12 has no PNG loader here, and raw
            // RGBA keeps the tray independent of extra decoder crates.
            let icon = tauri::image::Image::new_owned(
                include_bytes!("../icons/tray-32x32.rgba").to_vec(),
                32,
                32,
            );
            TrayIconBuilder::with_id("main-tray")
                .icon(icon)
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_tray_icon_event(|tray, event| {
                    if matches!(
                        event,
                        TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state: MouseButtonState::Up,
                            ..
                        }
                    ) {
                        Host(tray.app_handle().clone()).show();
                    }
                })
                .on_menu_event(|app, event| dispatch_menu_action(app, event.id().as_ref()))
                .build(app)?;
            let host = Host(app.handle().clone());
            let refresh = app.handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                if let Err(error) = host.start() {
                    host.report(error);
                }
                refresh_routing_label(&refresh);
            });
            refresh_routing_label(app.handle());
            supervise_daemon_socket(app.handle());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Unable to build the desktop application");
    app.run(|handle, event| match event {
        tauri::RunEvent::ExitRequested {
            code: None, api, ..
        } => {
            api.prevent_exit();
            let host = Host(handle.clone());
            tauri::async_runtime::spawn_blocking(move || {
                if let Err(error) = DesktopLifecycle::new(host.clone(), host.clone()).quit() {
                    host.report(error);
                }
            });
        }
        tauri::RunEvent::Exit => {
            // macOS app-menu and dock Quit can bypass ExitRequested; stop the daemon
            // before the process leaves even when the guarded path was skipped.
            let state = handle.state::<DesktopState>();
            if let Ok(client) = Client::connect(&state.paths.endpoint)
                && let Err(error) =
                    stop_and_wait(&client, &state.paths.endpoint, Duration::from_secs(5))
            {
                eprintln!("desktop exit cleanup failed: {error}");
            }
        }
        _ => {}
    });
}
