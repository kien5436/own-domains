use own_domains_core::{CoreError, DomainService, SettingsStore};
use uuid::Uuid;

fn temp() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("own-domains-autostart-{}", Uuid::new_v4()))
}

#[test]
fn autostart_toggle_bumps_revision_and_preserves_network() {
    let directory = temp();
    let service = DomainService::new(SettingsStore::new(&directory));
    service
        .update_network("192.168.1.20".into(), vec!["1.1.1.1".into()], 0)
        .unwrap();

    let updated = service.set_launch_on_login(true, 1).unwrap();
    assert_eq!(updated.revision, 2);
    assert!(updated.launch_on_login());
    assert_eq!(updated.lan_address, "192.168.1.20");

    // Network updates preserve the flag.
    let preserved = service
        .update_network("192.168.1.21".into(), vec!["1.1.1.1".into()], 2)
        .unwrap();
    assert!(preserved.launch_on_login());

    // Stale revision is rejected.
    assert!(matches!(
        service.set_launch_on_login(false, 2),
        Err(CoreError::RevisionConflict { .. })
    ));
    std::fs::remove_dir_all(directory).unwrap();
}
