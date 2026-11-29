use own_domains_core::{DomainService, SettingsStore};
use own_domains_daemon::{DaemonState, UnavailableRuntimeBackend};
use own_domains_protocol::{Command, CommandResult, PROTOCOL_VERSION, RequestEnvelope};
use std::sync::Arc;

fn state() -> DaemonState {
    let path = std::env::temp_dir().join(format!("own-domains-autostart-{}", uuid::Uuid::new_v4()));
    DaemonState::new(
        DomainService::new(SettingsStore::new(path)),
        Arc::new(UnavailableRuntimeBackend),
    )
}

#[test]
fn update_autostart_persists_flag_without_runtime() {
    let state = state();
    let response = state.handle(RequestEnvelope {
        protocol_version: PROTOCOL_VERSION,
        request_id: "a1".into(),
        command: Command::UpdateAutostart {
            enabled: true,
            expected_revision: 0,
        },
    });
    let settings = match response.result {
        Ok(CommandResult::Mutation(mutation)) => mutation.settings,
        other => panic!("expected mutation, got {other:?}"),
    };
    assert_eq!(settings.revision, 1);
    assert!(settings.launch_on_login());
}
