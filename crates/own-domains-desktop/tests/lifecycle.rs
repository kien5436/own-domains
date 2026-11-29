use own_domains_desktop::bridge::BridgeError;
use own_domains_desktop::lifecycle::ROUTING_CHANGED_EVENT;
use own_domains_desktop::lifecycle::SocketChange;
use own_domains_desktop::lifecycle::socket_file_touched;
use own_domains_desktop::lifecycle::tray_refresh_needed;
use own_domains_desktop::lifecycle::{
    ABOUT_MENU_ID, APP_AUTHOR, APP_HOMEPAGE, DesktopLifecycle, LifecycleBackend, QUIT_MENU_ID,
    ROUTING_MENU_ID, SHOW_MENU_ID, WindowActions, about_credits, about_menu_label, app_version,
    handle_menu_action, handle_routing_action, is_routing_active, routing_label,
};
use own_domains_protocol::RuntimeStatus;
use std::sync::{Arc, Mutex};
#[derive(Clone)]
struct Fake(Arc<Mutex<Vec<&'static str>>>, bool);
impl LifecycleBackend for Fake {
    fn start(&self) -> Result<(), BridgeError> {
        self.0.lock().unwrap().push("start");
        Ok(())
    }
    fn stop(&self) -> Result<(), BridgeError> {
        self.0.lock().unwrap().push("stop");
        if self.1 {
            Err(BridgeError::Transport {
                message: "partial cleanup: Caddy is still listening on 8080".into(),
            })
        } else {
            Ok(())
        }
    }
}
impl WindowActions for Fake {
    fn show(&self) {
        self.0.lock().unwrap().push("show");
    }
    fn hide(&self) {
        self.0.lock().unwrap().push("hide");
    }
    fn exit(&self) {
        self.0.lock().unwrap().push("exit");
    }
}
#[test]
fn close_and_second_launch_only_change_window_visibility() {
    let fake = Fake(Default::default(), false);
    let lifecycle = DesktopLifecycle::new(fake.clone(), fake.clone());
    lifecycle.close();
    lifecycle.show();
    assert_eq!(*fake.0.lock().unwrap(), vec!["hide", "show"]);
}
#[test]
fn stop_only_stops_the_backend_without_exiting_or_hiding() {
    let fake = Fake(Default::default(), false);
    let lifecycle = DesktopLifecycle::new(fake.clone(), fake.clone());
    lifecycle.stop().unwrap();
    assert_eq!(*fake.0.lock().unwrap(), vec!["stop"]);
}
#[test]
fn quit_menu_action_stops_before_exit() {
    let fake = Fake(Default::default(), false);
    let result = handle_menu_action(QUIT_MENU_ID, fake.clone(), fake.clone());
    assert!(result.unwrap().is_ok());
    assert_eq!(*fake.0.lock().unwrap(), vec!["stop", "exit"]);
}

#[test]
fn show_menu_action_only_restores_the_window() {
    let fake = Fake(Default::default(), false);
    let result = handle_menu_action(SHOW_MENU_ID, fake.clone(), fake.clone());
    assert!(result.unwrap().is_ok());
    assert_eq!(*fake.0.lock().unwrap(), vec!["show"]);
}

#[test]
fn unknown_menu_action_is_ignored() {
    let fake = Fake(Default::default(), false);
    assert!(handle_menu_action("unknown", fake.clone(), fake.clone()).is_none());
    assert!(fake.0.lock().unwrap().is_empty());
}

#[test]
fn about_menu_action_has_stable_id_and_label() {
    assert_eq!(ABOUT_MENU_ID, "about");
    assert_eq!(about_menu_label(), "About Own Domains");
}

#[test]
fn about_panel_names_the_author_and_home_page() {
    assert_eq!(APP_AUTHOR, "Phạm Trung Kiên");
    assert_eq!(APP_HOMEPAGE, "https://github.com/kien5436/own-domains");
    assert_eq!(app_version(), "0.1.0");
    assert!(!about_credits().contains('©'));
    assert!(about_credits().contains(&format!("Author: {APP_AUTHOR}")));
    assert!(about_credits().contains(&format!("Home page: {APP_HOMEPAGE}")));
}

#[test]
fn routing_changed_event_has_a_stable_name() {
    assert_eq!(ROUTING_CHANGED_EVENT, "routing-changed");
}

#[test]
fn tray_refresh_triggers_only_when_the_routing_label_would_change() {
    assert!(!tray_refresh_needed(
        "Stop routing",
        &RuntimeStatus::Running
    ));
    assert!(tray_refresh_needed(
        "Start routing",
        &RuntimeStatus::Running
    ));
    assert!(tray_refresh_needed("Stop routing", &RuntimeStatus::Stopped));
    assert!(!tray_refresh_needed(
        "Start routing",
        &RuntimeStatus::Stopped
    ));
}

#[test]
fn routing_toggle_labels_reflect_runtime_status() {
    assert_eq!(ROUTING_MENU_ID, "routing");
    assert_eq!(routing_label(&RuntimeStatus::Stopped), "Start routing");
    assert_eq!(routing_label(&RuntimeStatus::Stopping), "Start routing");
    assert_eq!(routing_label(&RuntimeStatus::Error), "Start routing");
    assert_eq!(routing_label(&RuntimeStatus::Running), "Stop routing");
    assert_eq!(routing_label(&RuntimeStatus::Starting), "Stop routing");
    assert_eq!(routing_label(&RuntimeStatus::Degraded), "Stop routing");
    assert!(!is_routing_active(&RuntimeStatus::Stopped));
    assert!(is_routing_active(&RuntimeStatus::Running));
}

#[test]
fn routing_action_starts_when_inactive_and_stops_when_active() {
    let fake = Fake(Default::default(), false);
    handle_routing_action(fake.clone(), false).unwrap();
    handle_routing_action(fake.clone(), true).unwrap();
    assert_eq!(*fake.0.lock().unwrap(), vec!["start", "stop"]);
}

#[test]
fn quit_stops_before_exit_and_failed_shutdown_restores_window() {
    for fail in [false, true] {
        let fake = Fake(Default::default(), fail);
        let lifecycle = DesktopLifecycle::new(fake.clone(), fake.clone());
        match lifecycle.quit() {
            Ok(()) => assert!(!fail),
            Err(BridgeError::Transport { message }) => {
                assert!(fail);
                assert_eq!(message, "partial cleanup: Caddy is still listening on 8080");
            }
            Err(other) => panic!("unexpected quit error: {other:?}"),
        }
        assert_eq!(
            *fake.0.lock().unwrap(),
            if fail {
                vec!["stop", "show"]
            } else {
                vec!["stop", "exit"]
            }
        );
        assert!(!fake.0.lock().unwrap().contains(&"exit") || !fail);
    }
}

#[test]
fn socket_touch_detects_only_our_sock_create_or_remove() {
    use std::ffi::OsStr;
    use std::path::PathBuf;

    let sock = PathBuf::from("/tmp/state/daemon.sock");
    let other = PathBuf::from("/tmp/state/settings.json");
    let name = OsStr::new("daemon.sock");

    assert!(socket_file_touched(
        std::slice::from_ref(&sock),
        name,
        SocketChange::Created
    ));
    assert!(socket_file_touched(
        std::slice::from_ref(&sock),
        name,
        SocketChange::Removed
    ));
    assert!(!socket_file_touched(&[sock], name, SocketChange::Other));
    assert!(!socket_file_touched(&[other], name, SocketChange::Created));
    assert!(!socket_file_touched(&[], name, SocketChange::Removed));
}

#[test]
fn socket_modify_on_our_sock_also_triggers_a_reprobe() {
    use std::ffi::OsStr;
    use std::path::PathBuf;

    let sock = PathBuf::from("/tmp/state/daemon.sock");
    let name = OsStr::new("daemon.sock");

    assert!(socket_file_touched(
        std::slice::from_ref(&sock),
        name,
        SocketChange::Modified
    ));
}

#[test]
fn autostart_menu_entry_has_a_stable_id_and_label() {
    use own_domains_desktop::lifecycle::{AUTOSTART_MENU_ID, AUTOSTART_MENU_LABEL};
    assert_eq!(AUTOSTART_MENU_ID, "autostart");
    assert_eq!(AUTOSTART_MENU_LABEL, "Launch at Login");
}
