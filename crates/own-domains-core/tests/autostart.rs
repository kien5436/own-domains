use own_domains_core::Settings;

#[test]
fn launch_on_login_defaults_to_false_and_round_trips() {
    let mut settings = Settings::default();
    assert!(!settings.launch_on_login());

    settings.set_launch_on_login(true);
    assert!(settings.launch_on_login());

    // Unrelated extra keys survive the toggle.
    settings
        .extra
        .insert("other".into(), serde_json::Value::Bool(true));
    settings.set_launch_on_login(false);
    assert!(!settings.launch_on_login());
    assert_eq!(
        settings.extra.get("other"),
        Some(&serde_json::Value::Bool(true))
    );

    // Serde key is camelCase launchOnLogin.
    settings.set_launch_on_login(true);
    let value = serde_json::to_value(&settings).expect("settings should serialize");
    assert_eq!(value["launchOnLogin"], true);
    let parsed: Settings = serde_json::from_value(value).expect("should deserialize");
    assert!(parsed.launch_on_login());
}
