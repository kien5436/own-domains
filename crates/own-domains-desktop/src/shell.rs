#[cfg(not(target_os = "macos"))]
use crate::lifecycle::about_menu_label;
use crate::{
    bridge::{BridgeError, DesktopBridge, DesktopPaths},
    lifecycle::{
        ABOUT_MENU_ID, DesktopLifecycle, LifecycleBackend, QUIT_MENU_ID, SHOW_ABOUT_EVENT,
        SHOW_MENU_ID, WindowActions, about_credits, app_version, handle_menu_action,
    },
    subscription::Subscriptions,
};
use own_domains_client::{Client, ClientError, connect_or_launch, stop_and_wait};
use own_domains_protocol::{Command, CommandResult};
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
    menu::{AboutMetadata, Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};

// Runtime startup applies CoreDNS and Caddy configuration, which can take
// longer than the default IPC timeout on a cold start.
const START_TIMEOUT: Duration = Duration::from_secs(30);

struct DesktopState {
    paths: DesktopPaths,
    executable: PathBuf,
    subscriptions: Mutex<Subscriptions>,
    operation: Mutex<()>,
    last_error: Mutex<Option<BridgeError>>,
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
fn dispatch_menu_action(app: &tauri::AppHandle, id: &str) {
    let host = Host(app.clone());
    if id == ABOUT_MENU_ID {
        let _ = app.emit_to("main", SHOW_ABOUT_EVENT, ());
        host.show();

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
        let sink = Arc::new(move |subscription_id, event| match event {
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
    blocking(move || Host(app).start()).await
}
#[tauri::command]
async fn daemon_stop(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
) -> Result<(), BridgeError> {
    require_main(&window)?;
    blocking(move || Host(app).stop()).await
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
fn configuration() -> Result<(DesktopPaths, PathBuf), String> {
    let mut state_dir = std::env::var_os("OWN_DOMAINS_STATE_DIR").map(PathBuf::from);
    let mut socket = None;
    let mut pipe = None;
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
    Ok((paths, executable))
}
pub fn run() {
    let (paths, executable) = configuration().unwrap_or_else(|error| {
        eprintln!("{error}");
        std::process::exit(2);
    });
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            Host(app.clone()).show();
        }))
        .manage(DesktopState {
            paths,
            executable,
            subscriptions: Mutex::new(Subscriptions::default()),
            operation: Mutex::new(()),
            last_error: Mutex::new(None),
        })
        .invoke_handler(tauri::generate_handler![
            daemon_request,
            daemon_subscribe,
            daemon_unsubscribe,
            daemon_start,
            daemon_stop,
            desktop_quit,
            desktop_error
        ])
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let host = Host(window.app_handle().clone());
                DesktopLifecycle::new(host.clone(), host).close();
            }
        })
        .setup(|app| {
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
            let quit = MenuItem::with_id(app, QUIT_MENU_ID, "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &quit])?;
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
            tauri::async_runtime::spawn_blocking(move || {
                if let Err(error) = host.start() {
                    host.report(error);
                }
            });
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
