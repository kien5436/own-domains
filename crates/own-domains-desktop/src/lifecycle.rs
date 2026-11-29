use crate::bridge::BridgeError;
pub const SHOW_MENU_ID: &str = "show";
pub const ROUTING_MENU_ID: &str = "routing";
pub const QUIT_MENU_ID: &str = "quit";
pub const START_ROUTING_LABEL: &str = "Start routing";
pub const STOP_ROUTING_LABEL: &str = "Stop routing";
pub const ABOUT_MENU_ID: &str = "about";
pub const AUTOSTART_MENU_ID: &str = "autostart";
pub const AUTOSTART_MENU_LABEL: &str = "Launch at Login";
pub const SHOW_ABOUT_EVENT: &str = "show-about";
pub const ROUTING_CHANGED_EVENT: &str = "routing-changed";
pub const APP_AUTHOR: &str = "Phạm Trung Kiên";
pub const APP_HOMEPAGE: &str = "https://github.com/kien5436/own-domains";

pub fn about_menu_label() -> &'static str {
    "About Own Domains"
}

pub fn app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub fn about_credits() -> String {
    format!("Author: {APP_AUTHOR}\nHome page: {APP_HOMEPAGE}")
}

pub fn is_routing_active(status: &own_domains_protocol::RuntimeStatus) -> bool {
    use own_domains_protocol::RuntimeStatus as S;
    matches!(status, S::Running | S::Starting | S::Degraded)
}

pub fn routing_label(status: &own_domains_protocol::RuntimeStatus) -> &'static str {
    if is_routing_active(status) {
        STOP_ROUTING_LABEL
    } else {
        START_ROUTING_LABEL
    }
}

/// True when the daemon status would render a different tray label than the
/// one currently shown, so background updates only touch the menu on change
/// (CLI start/stop bypasses the desktop app entirely).
pub fn tray_refresh_needed(
    current_label: &str,
    status: &own_domains_protocol::RuntimeStatus,
) -> bool {
    routing_label(status) != current_label
}

/// Coarse file-system change for the daemon socket, mapped from the watcher
/// backend so the decision logic stays dependency-free and unit-testable.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SocketChange {
    Created,
    Removed,
    Modified,
    Other,
}

/// True when a watched-directory event batch touches our socket file.
/// Creation and removal are the birth/death signals; modification covers
/// backends that report a fresh bind as metadata noise instead of a create.
pub fn socket_file_touched(
    paths: &[std::path::PathBuf],
    socket_file_name: &std::ffi::OsStr,
    change: SocketChange,
) -> bool {
    matches!(
        change,
        SocketChange::Created | SocketChange::Removed | SocketChange::Modified
    ) && paths.iter().any(|path| {
        path.file_name()
            .is_some_and(|name| name == socket_file_name)
    })
}

pub fn handle_routing_action<B: LifecycleBackend>(
    backend: B,
    active: bool,
) -> Result<(), BridgeError> {
    if active {
        backend.stop()
    } else {
        backend.start()
    }
}
pub trait LifecycleBackend {
    fn start(&self) -> Result<(), BridgeError>;
    fn stop(&self) -> Result<(), BridgeError>;
}
pub trait WindowActions {
    fn show(&self);
    fn hide(&self);
    fn exit(&self);
}
pub struct DesktopLifecycle<B, W> {
    backend: B,
    window: W,
}
impl<B: LifecycleBackend, W: WindowActions> DesktopLifecycle<B, W> {
    pub fn new(backend: B, window: W) -> Self {
        Self { backend, window }
    }
    pub fn start(&self) -> Result<(), BridgeError> {
        self.backend.start()
    }
    pub fn stop(&self) -> Result<(), BridgeError> {
        self.backend.stop()
    }
    pub fn close(&self) {
        self.window.hide();
    }
    pub fn show(&self) {
        self.window.show();
    }
    pub fn quit(&self) -> Result<(), BridgeError> {
        match self.backend.stop() {
            Ok(()) => {
                self.window.exit();
                Ok(())
            }
            Err(error) => {
                self.window.show();
                Err(error)
            }
        }
    }
}

pub fn handle_menu_action<B: LifecycleBackend, W: WindowActions>(
    id: &str,
    backend: B,
    window: W,
) -> Option<Result<(), BridgeError>> {
    match id {
        SHOW_MENU_ID => {
            window.show();
            Some(Ok(()))
        }
        QUIT_MENU_ID => Some(DesktopLifecycle::new(backend, window).quit()),
        _ => None,
    }
}
