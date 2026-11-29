//! Headless daemon autostart at OS login for CLI users.
//!
//! Separate OS entries from the desktop app's login item
//! (`own-domains-desktop` `APP_LOGIN_ITEM_NAME`), sharing the daemon
//! `launchOnLogin` settings flag. Double-launch is safe: the second
//! starter attaches via `connect_or_launch` or loses the process lock.

/// Label of the CLI-managed macOS LaunchAgent. Must differ from the
/// desktop app's login-item name (`Own Domains`).
pub const CLI_LOGIN_LABEL: &str = "app.owndomains.daemon";
/// Desktop app login-item name. Must match
/// `own-domains-desktop::autostart::APP_LOGIN_ITEM_NAME`.
pub const APP_LOGIN_ITEM_NAME: &str = "Own Domains";

use std::path::{Path, PathBuf};

/// Snapshot of both login entries for `autostart status`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EntryStates {
    pub cli_enabled: bool,
    pub app_present: bool,
}

/// Reads the CLI entry state and the desktop app entry presence.
/// Never mutates. Windows returns an unsupported error.
pub fn probe() -> std::io::Result<EntryStates> {
    #[cfg(target_os = "macos")]
    {
        let home = user_home()?;
        // SAFETY: getuid takes no arguments and always succeeds; the real
        // UID (not euid) targets the invoking user's login session under sudo.
        let uid = unsafe { libc::getuid() };
        Ok(EntryStates {
            cli_enabled: macos::is_enabled(&LiveRunner, &home, uid)?,
            app_present: macos::app_entry_present(&home),
        })
    }
    #[cfg(target_os = "linux")]
    {
        let config_home = linux::config_home();
        Ok(EntryStates {
            cli_enabled: linux::is_enabled(&LiveRunner)?,
            app_present: linux::app_entry_present(&config_home),
        })
    }
    #[cfg(target_os = "windows")]
    {
        Err(std::io::Error::other(
            "autostart is not supported on Windows yet",
        ))
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        Err(std::io::Error::other(
            "autostart is unsupported on this platform",
        ))
    }
}

/// Creates/updates (or removes, when `enabled` is false) the CLI-managed OS
/// entry for a headless daemon start. Windows returns an unsupported error.
pub fn set_enabled(enabled: bool, daemon: &Path, state_dir: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        let home = user_home()?;
        // SAFETY: see `probe`.
        let uid = unsafe { libc::getuid() };
        if enabled {
            macos::enable(&LiveRunner, &home, uid, daemon, state_dir)
        } else {
            macos::disable(&LiveRunner, &home, uid)
        }
    }
    #[cfg(target_os = "linux")]
    {
        let config_home = linux::config_home();
        if enabled {
            linux::enable(&LiveRunner, &config_home, daemon, state_dir)
        } else {
            linux::disable(&LiveRunner, &config_home)
        }
    }
    #[cfg(target_os = "windows")]
    {
        let _ = (enabled, daemon, state_dir);
        Err(std::io::Error::other(
            "autostart is not supported on Windows yet",
        ))
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = (enabled, daemon, state_dir);
        Err(std::io::Error::other(
            "autostart is unsupported on this platform",
        ))
    }
}

#[cfg(target_os = "macos")]
fn user_home() -> std::io::Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute())
        .ok_or_else(|| std::io::Error::other("unable to determine the home directory ($HOME)"))
}

/// Outcome of one helper invocation. `success` mirrors process exit status.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RunOutcome {
    pub success: bool,
}

/// Spawns OS helpers (`launchctl`, `systemctl`). Injectable for tests.
pub trait Runner {
    fn run(&self, program: &str, args: &[&str]) -> std::io::Result<RunOutcome>;
}

/// Live runner delegating to the OS.
pub struct LiveRunner;

impl Runner for LiveRunner {
    fn run(&self, program: &str, args: &[&str]) -> std::io::Result<RunOutcome> {
        Ok(RunOutcome {
            success: std::process::Command::new(program)
                .args(args)
                .status()?
                .success(),
        })
    }
}

fn write_entry(path: &Path, contents: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, contents)
}

/// macOS LaunchAgent entry management via `launchctl bootstrap/bootout`.
/// Always compiled: `probe`/`set_enabled` use it on macOS and tests cover
/// it hermetically on every host.
#[cfg(any(test, target_os = "macos"))]
pub mod macos {
    use super::{APP_LOGIN_ITEM_NAME, CLI_LOGIN_LABEL, Runner};
    use std::path::{Path, PathBuf};

    /// macOS LaunchAgent plist starting the daemon headless with an explicit
    /// state dir so custom registries survive login.
    pub fn launch_agent_plist(label: &str, daemon: &Path, state_dir: &Path) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{label}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{daemon}</string>
        <string>--state-dir</string>
        <string>{state_dir}</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
</dict>
</plist>
"#,
            daemon = daemon.display(),
            state_dir = state_dir.display(),
        )
    }

    /// `~/Library/LaunchAgents/<label>.plist`.
    pub fn launch_agent_path(home: &Path, label: &str) -> PathBuf {
        home.join("Library/LaunchAgents")
            .join(format!("{label}.plist"))
    }

    /// LaunchAgent plist managed by the desktop app's login item.
    pub fn app_entry_plist_path(home: &Path) -> PathBuf {
        launch_agent_path(home, APP_LOGIN_ITEM_NAME)
    }

    fn domain(uid: u32) -> String {
        format!("gui/{uid}")
    }

    fn service(domain: &str) -> String {
        format!("{domain}/{CLI_LOGIN_LABEL}")
    }

    /// Writes the plist and bootstraps it into the user's login session.
    pub fn enable(
        runner: &impl Runner,
        home: &Path,
        uid: u32,
        daemon: &Path,
        state_dir: &Path,
    ) -> std::io::Result<()> {
        let path = launch_agent_path(home, CLI_LOGIN_LABEL);
        super::write_entry(
            &path,
            &launch_agent_plist(CLI_LOGIN_LABEL, daemon, state_dir),
        )?;
        let domain = domain(uid);
        let status = runner.run(
            "launchctl",
            &["bootstrap", &domain, &path.to_string_lossy()],
        )?;
        if status.success {
            Ok(())
        } else {
            Err(std::io::Error::other("launchctl bootstrap failed"))
        }
    }

    /// Boots the entry out of the login session and removes its plist.
    pub fn disable(runner: &impl Runner, home: &Path, uid: u32) -> std::io::Result<()> {
        let domain = domain(uid);
        let _ = runner.run("launchctl", &["bootout", &service(&domain)]);
        let path = launch_agent_path(home, CLI_LOGIN_LABEL);
        if path.exists() {
            std::fs::remove_file(&path)?;
        }
        Ok(())
    }

    /// True only when the plist exists AND launchd reports it loaded, so a
    /// leftover file from an unmanaged copy cannot read as enabled.
    pub fn is_enabled(runner: &impl Runner, home: &Path, uid: u32) -> std::io::Result<bool> {
        if !launch_agent_path(home, CLI_LOGIN_LABEL).is_file() {
            return Ok(false);
        }
        let domain = domain(uid);
        Ok(runner
            .run("launchctl", &["print", &service(&domain)])?
            .success)
    }

    /// True when the desktop app's login item plist exists. Loaded state is
    /// owned by the app; the CLI reports presence only.
    pub fn app_entry_present(home: &Path) -> bool {
        app_entry_plist_path(home).is_file()
    }
}

/// Linux systemd user-unit entry management via `systemctl --user`.
/// Always compiled: `probe`/`set_enabled` use it on Linux and tests cover
/// it hermetically on every host.
#[cfg(any(test, target_os = "linux"))]
pub mod linux {
    use super::{APP_LOGIN_ITEM_NAME, Runner};
    use std::path::{Path, PathBuf};

    /// Filename of the CLI-managed Linux systemd user unit.
    pub const CLI_SYSTEMD_UNIT: &str = "own-domains-daemon.service";

    /// `$XDG_CONFIG_HOME`, falling back to `~/.config`.
    pub fn config_home() -> PathBuf {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .unwrap_or_else(|| {
                std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .filter(|home| home.is_absolute())
                    .unwrap_or_else(|| PathBuf::from("/tmp"))
                    .join(".config")
            })
    }

    /// systemd user unit starting the daemon headless with an explicit
    /// state dir.
    pub fn systemd_unit(daemon: &Path, state_dir: &Path) -> String {
        format!(
            "[Unit]\nDescription=Own Domains daemon\nAfter=network-online.target\nWants=network-online.target\n\n[Service]\nExecStart={daemon} --state-dir {state_dir}\nRestart=on-failure\n\n[Install]\nWantedBy=default.target\n",
            daemon = daemon.display(),
            state_dir = state_dir.display(),
        )
    }

    /// `$XDG_CONFIG_HOME/systemd/user/<unit>`.
    pub fn systemd_unit_path(config_home: &Path) -> PathBuf {
        config_home.join("systemd/user").join(CLI_SYSTEMD_UNIT)
    }

    /// XDG autostart dir used by the desktop app's login item.
    pub fn xdg_autostart_dir(config_home: &Path) -> PathBuf {
        config_home.join("autostart")
    }

    /// Desktop entry managed by the desktop app's login item
    /// (`<app name>.desktop`, mirroring `auto_launch` XDG naming).
    pub fn app_entry_desktop_path(config_home: &Path) -> PathBuf {
        xdg_autostart_dir(config_home).join(format!("{APP_LOGIN_ITEM_NAME}.desktop"))
    }

    /// `true` when the desktop app's XDG autostart entry exists.
    pub fn app_entry_present(config_home: &Path) -> bool {
        app_entry_desktop_path(config_home).is_file()
    }

    /// Writes the unit, reloads the user manager, and enables it for login.
    pub fn enable(
        runner: &impl Runner,
        config_home: &Path,
        daemon: &Path,
        state_dir: &Path,
    ) -> std::io::Result<()> {
        let path = systemd_unit_path(config_home);
        super::write_entry(&path, &systemd_unit(daemon, state_dir))?;
        for command in [
            vec!["--user", "daemon-reload"],
            vec!["--user", "enable", CLI_SYSTEMD_UNIT],
        ] {
            let status = runner.run("systemctl", &command)?;
            if !status.success {
                return Err(std::io::Error::other(format!(
                    "systemctl {} failed",
                    command.join(" ")
                )));
            }
        }
        Ok(())
    }

    /// Disables the unit and removes the file this command manages.
    pub fn disable(runner: &impl Runner, config_home: &Path) -> std::io::Result<()> {
        let _ = runner.run("systemctl", &["--user", "disable", CLI_SYSTEMD_UNIT]);
        let path = systemd_unit_path(config_home);
        if path.exists() {
            std::fs::remove_file(&path)?;
        }
        Ok(())
    }

    /// True when `systemctl --user is-enabled` reports `enabled`.
    pub fn is_enabled(runner: &impl Runner) -> std::io::Result<bool> {
        Ok(runner
            .run("systemctl", &["--user", "is-enabled", CLI_SYSTEMD_UNIT])?
            .success)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_and_app_entries_use_distinct_labels() {
        assert_eq!(CLI_LOGIN_LABEL, "app.owndomains.daemon");
        assert_eq!(linux::CLI_SYSTEMD_UNIT, "own-domains-daemon.service");
        assert_eq!(APP_LOGIN_ITEM_NAME, "Own Domains");
        assert_ne!(CLI_LOGIN_LABEL, APP_LOGIN_ITEM_NAME);
    }

    #[test]
    fn launch_agent_plist_carries_label_daemon_and_state_dir() {
        let plist = macos::launch_agent_plist(
            CLI_LOGIN_LABEL,
            std::path::Path::new("/usr/local/bin/own-domains-daemon"),
            std::path::Path::new("/tmp/od-state"),
        );
        assert!(plist.contains("<key>Label</key>"));
        assert!(plist.contains(CLI_LOGIN_LABEL));
        assert!(plist.contains("/usr/local/bin/own-domains-daemon"));
        assert!(plist.contains("--state-dir"));
        assert!(plist.contains("/tmp/od-state"));
        assert!(plist.contains("<key>RunAtLoad</key>"));
        assert!(plist.contains("<true/>"));
    }

    #[test]
    fn launch_agent_path_lives_under_user_agents() {
        let path = macos::launch_agent_path(std::path::Path::new("/Users/test"), CLI_LOGIN_LABEL);
        assert_eq!(
            path,
            std::path::Path::new("/Users/test/Library/LaunchAgents/app.owndomains.daemon.plist")
        );
    }

    #[test]
    fn app_entry_plist_path_uses_the_pinned_app_name() {
        let path = macos::app_entry_plist_path(std::path::Path::new("/Users/test"));
        assert_eq!(
            path,
            std::path::Path::new("/Users/test/Library/LaunchAgents/Own Domains.plist")
        );
    }

    #[test]
    fn systemd_unit_starts_the_daemon_with_state_dir() {
        let unit = linux::systemd_unit(
            std::path::Path::new("/usr/bin/own-domains-daemon"),
            std::path::Path::new("/home/test/.local/state/own-domains"),
        );
        assert!(unit.contains("Description=Own Domains daemon"));
        assert!(unit.contains(
            "ExecStart=/usr/bin/own-domains-daemon --state-dir /home/test/.local/state/own-domains"
        ));
        assert!(unit.contains("WantedBy=default.target"));
    }

    #[test]
    fn systemd_unit_path_lives_under_user_config() {
        let path = linux::systemd_unit_path(std::path::Path::new("/home/test/.config"));
        assert_eq!(
            path,
            std::path::Path::new("/home/test/.config/systemd/user/own-domains-daemon.service")
        );
    }

    #[test]
    fn xdg_helpers_point_at_the_pinned_app_desktop_file() {
        let config = std::path::Path::new("/home/test/.config");
        assert_eq!(
            linux::xdg_autostart_dir(config),
            std::path::Path::new("/home/test/.config/autostart")
        );
        assert_eq!(
            linux::app_entry_desktop_path(config),
            std::path::Path::new("/home/test/.config/autostart/Own Domains.desktop")
        );
        assert!(!linux::app_entry_present(config));
    }

    #[test]
    fn linux_app_entry_present_detects_the_desktop_file() {
        let dir = tempfile_home("linux-app-entry");
        assert!(!linux::app_entry_present(&dir));
        let file = linux::app_entry_desktop_path(&dir);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "x").unwrap();
        assert!(linux::app_entry_present(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn linux_config_home_honors_xdg_with_home_fallback() {
        let dir = tempfile_home("linux-config-home");
        let previous = std::env::var_os("XDG_CONFIG_HOME");
        // SAFETY: no other test in this binary reads process env concurrently.
        unsafe {
            std::env::set_var("XDG_CONFIG_HOME", dir.join("xdg"));
        }
        assert_eq!(linux::config_home(), dir.join("xdg"));
        unsafe {
            match previous {
                Some(value) => std::env::set_var("XDG_CONFIG_HOME", value),
                None => std::env::remove_var("XDG_CONFIG_HOME"),
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    struct FakeRunner {
        commands: std::sync::Mutex<Vec<(String, Vec<String>)>>,
        succeed: bool,
    }

    impl FakeRunner {
        fn new(succeed: bool) -> Self {
            Self {
                commands: std::sync::Mutex::new(Vec::new()),
                succeed,
            }
        }
    }

    impl super::Runner for FakeRunner {
        fn run(&self, program: &str, args: &[&str]) -> std::io::Result<super::RunOutcome> {
            self.commands.lock().unwrap().push((
                program.to_string(),
                args.iter().map(|arg| arg.to_string()).collect(),
            ));
            Ok(super::RunOutcome {
                success: self.succeed,
            })
        }
    }

    #[test]
    fn macos_enable_writes_plist_and_bootstraps() {
        let home = tempfile_home("macos-enable");
        let runner = FakeRunner::new(true);
        super::macos::enable(
            &runner,
            &home,
            501,
            std::path::Path::new("/usr/local/bin/own-domains-daemon"),
            std::path::Path::new("/tmp/od-state"),
        )
        .unwrap();
        let plist = home.join("Library/LaunchAgents/app.owndomains.daemon.plist");
        assert!(plist.is_file());
        let commands = runner.commands.lock().unwrap();
        assert!(
            commands.iter().any(|(program, args)| program == "launchctl"
                && args.first().map(String::as_str) == Some("bootstrap")
                && args.iter().any(|arg| arg.contains("gui/501"))),
            "bootstrap missing: {commands:?}"
        );
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn macos_disable_boots_out_and_removes_plist() {
        let home = tempfile_home("macos-disable");
        let plist = super::macos::launch_agent_path(&home, super::CLI_LOGIN_LABEL);
        std::fs::create_dir_all(plist.parent().unwrap()).unwrap();
        std::fs::write(&plist, "old").unwrap();
        let runner = FakeRunner::new(false);
        super::macos::disable(&runner, &home, 501).unwrap();
        assert!(!plist.exists());
        let commands = runner.commands.lock().unwrap();
        assert!(
            commands.iter().any(|(program, args)| program == "launchctl"
                && args.first().map(String::as_str) == Some("bootout")
                && args
                    .iter()
                    .any(|arg| arg == "gui/501/app.owndomains.daemon")),
            "bootout missing: {commands:?}"
        );
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn macos_status_requires_plist_and_loaded_service() {
        let home = tempfile_home("macos-status");
        let runner = FakeRunner::new(true);
        assert!(!super::macos::is_enabled(&runner, &home, 501).unwrap());
        std::fs::create_dir_all(home.join("Library/LaunchAgents")).unwrap();
        std::fs::write(
            super::macos::launch_agent_path(&home, super::CLI_LOGIN_LABEL),
            "x",
        )
        .unwrap();
        assert!(super::macos::is_enabled(&runner, &home, 501).unwrap());
        let failing = FakeRunner::new(false);
        assert!(!super::macos::is_enabled(&failing, &home, 501).unwrap());
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn linux_enable_writes_unit_reloads_and_enables() {
        let config_home = tempfile_home("linux-enable");
        let runner = FakeRunner::new(true);
        super::linux::enable(
            &runner,
            &config_home,
            std::path::Path::new("/usr/bin/own-domains-daemon"),
            std::path::Path::new("/home/test/.local/state/own-domains"),
        )
        .unwrap();
        let unit = config_home.join("systemd/user/own-domains-daemon.service");
        assert!(unit.is_file());
        let commands = runner.commands.lock().unwrap();
        assert_eq!(
            *commands,
            vec![
                (
                    "systemctl".to_string(),
                    vec!["--user".to_string(), "daemon-reload".to_string()]
                ),
                (
                    "systemctl".to_string(),
                    vec![
                        "--user".to_string(),
                        "enable".to_string(),
                        "own-domains-daemon.service".to_string()
                    ]
                ),
            ]
        );
        std::fs::remove_dir_all(&config_home).unwrap();
    }

    #[test]
    fn linux_disable_disables_and_removes_unit() {
        let config_home = tempfile_home("linux-disable");
        let unit = super::linux::systemd_unit_path(&config_home);
        std::fs::create_dir_all(unit.parent().unwrap()).unwrap();
        std::fs::write(&unit, "old").unwrap();
        let runner = FakeRunner::new(false);
        super::linux::disable(&runner, &config_home).unwrap();
        assert!(!unit.exists());
        let commands = runner.commands.lock().unwrap();
        assert!(
            commands.iter().any(|(program, args)| program == "systemctl"
                && args == &["--user", "disable", "own-domains-daemon.service"]),
            "disable missing: {commands:?}"
        );
        std::fs::remove_dir_all(&config_home).unwrap();
    }

    #[test]
    fn linux_status_reflects_is_enabled() {
        let config_home = tempfile_home("linux-status");
        assert!(!super::linux::is_enabled(&FakeRunner::new(false)).unwrap());
        assert!(super::linux::is_enabled(&FakeRunner::new(true)).unwrap());
        std::fs::remove_dir_all(&config_home).unwrap();
    }

    fn tempfile_home(label: &str) -> std::path::PathBuf {
        let home = std::env::temp_dir().join(format!(
            "own-domains-cli-{label}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&home).unwrap();
        home
    }
}
