/// Pure autostart decisions: no Tauri dependency so the logic stays
/// unit-testable headless. The `tauri-plugin-autostart` calls live in
/// `shell.rs` and map onto these decisions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SyncAction {
    Enable,
    Disable,
    Noop,
}

/// Login-item name registered with the OS by the desktop app.
///
/// Pinned explicitly (instead of the Tauri package-name default) so the
/// CLI `autostart status` can report the app entry by a stable label.
/// Must stay distinct from the CLI-managed `app.owndomains.daemon` entry.
pub const APP_LOGIN_ITEM_NAME: &str = "Own Domains";

/// True when the process was launched via the OS login item.
pub fn is_autostart_launch<'a>(args: impl Iterator<Item = &'a String>) -> bool {
    args.skip(1)
        .any(|arg| arg == "--autostart" || arg == "--autostart-hidden")
}

/// Reconcile the OS login item with the persisted desired state.
pub fn sync_action(os_enabled: bool, desired: bool) -> SyncAction {
    match (os_enabled, desired) {
        (false, true) => SyncAction::Enable,
        (true, false) => SyncAction::Disable,
        _ => SyncAction::Noop,
    }
}

/// Checked state the tray toggle should move to: always the opposite of
/// the current OS entry, so a stale checkmark self-heals on next click.
pub fn toggle_target(currently_enabled: bool) -> bool {
    !currently_enabled
}

/// Visibility for a fresh launch: autostart launches start hidden in the
/// tray; manual launches show the window.
pub fn start_hidden(autostart_launch: bool) -> bool {
    autostart_launch
}
