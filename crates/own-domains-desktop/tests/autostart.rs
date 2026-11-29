use own_domains_desktop::autostart::{
    APP_LOGIN_ITEM_NAME, SyncAction, is_autostart_launch, start_hidden, sync_action, toggle_target,
};

#[test]
fn detects_autostart_launch_flags() {
    let args = vec!["app".to_string(), "--autostart".to_string()];
    assert!(is_autostart_launch(args.iter()));
    let args = vec!["app".to_string(), "--autostart-hidden".to_string()];
    assert!(is_autostart_launch(args.iter()));
    let args = vec!["app".to_string()];
    assert!(!is_autostart_launch(args.iter()));
    let args = vec![
        "app".to_string(),
        "--state-dir".to_string(),
        "/tmp/x".to_string(),
    ];
    assert!(!is_autostart_launch(args.iter()));
}

#[test]
fn sync_decides_enable_disable_or_noop() {
    assert_eq!(sync_action(false, true), SyncAction::Enable);
    assert_eq!(sync_action(true, false), SyncAction::Disable);
    assert_eq!(sync_action(true, true), SyncAction::Noop);
    assert_eq!(sync_action(false, false), SyncAction::Noop);
}

#[test]
fn autostart_launches_start_hidden() {
    assert!(start_hidden(true));
    assert!(!start_hidden(false));
}

#[test]
fn app_login_item_label_is_pinned_for_cli_status() {
    assert_eq!(APP_LOGIN_ITEM_NAME, "Own Domains");
    assert_ne!(APP_LOGIN_ITEM_NAME, "app.owndomains.daemon");
}

#[test]
fn tray_toggle_targets_the_opposite_state() {
    assert!(toggle_target(false));
    assert!(!toggle_target(true));
}
