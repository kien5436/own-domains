# CLI Autostart Plan

## Goal
`own-domains autostart enable|disable|status` manages headless daemon autostart at OS login for CLI users. The OS entry is separate from the desktop app's login item; both flip the shared daemon `launchOnLogin` flag; `status` reports the flag plus both entries. Double-launch is safe (`connect_or_launch` attaches, process lock rejects the loser). macOS + Linux live; Windows returns an actionable unsupported error.

## Constraints
- Stay on `feat/autostart-tray`; no commits without approval.
- CLI entry labels must never collide with the app entry: app `Own Domains` (pinned via plugin Builder), CLI `app.owndomains.daemon` / `own-domains-daemon.service`.
- User-level only: no sudo for autostart itself (LaunchAgents dir, `systemctl --user`). Explicit `--state-dir` baked into entries so custom registries survive login.
- Reuse `daemon_executable()` sibling resolution; honor `OWN_DOMAINS_DAEMON`.
- Offline support: enable/disable/status must work with no daemon running (in-process `DaemonState`, same as other mutations).

## Out of Scope
- Windows autostart (actionable error + documented as pending).
- Changing desktop behavior beyond pinning the login-item label (never shipped, no migration needed).
- Encrypted-DNS, GUI changes.

## Verification Commands
- test: `cargo test -p own-domains-cli`
- test: `cargo test --workspace`
- lint: `cargo fmt --check -p own-domains-cli` (repo has no clippy gate; eslint untouched)
- build: `cargo check --workspace --all-targets`

### Task 1: Pin the app login-item label
Files:
- modify `crates/own-domains-desktop/src/shell.rs` (replace `init()` with `Builder` + explicit app name)
- modify `crates/own-domains-desktop/src/autostart.rs` (add `pub const APP_LOGIN_ITEM_NAME: &str = "Own Domains"`)
- extend `crates/own-domains-desktop/tests/autostart.rs`

Steps:
1. Write test: `APP_LOGIN_ITEM_NAME` equals `"Own Domains"` and differs from the CLI label constant value documented in the comment.
2. Run `cargo test -p own-domains-desktop --test autostart`; confirm it fails (const missing).
3. Implement: const + Builder chain (verify exact Builder method names from the vendored plugin source first).
4. Run the test; confirm it passes.
5. Run `cargo check -p own-domains-desktop --features desktop`; confirm it compiles.

Done when: app login item has a CLI-agreed label and the desktop feature still compiles.

### Task 2: Pure OS-entry builders
Files:
- create `crates/own-domains-cli/src/platform/autostart.rs`
- modify `crates/own-domains-cli/src/platform/mod.rs` (wire module)

Steps:
1. Write test: `cli_entry_label()` is `app.owndomains.daemon` (macOS) / `own-domains-daemon.service` (Linux); `launch_agent_plist(label, daemon, state_dir)` contains Label, both ProgramArguments, RunAtLoad; `systemd_unit(daemon, state_dir)` contains Description, ExecStart with `--state-dir`, `WantedBy=default.target`; `app_entry_plist_path(home)` ends with `Own Domains.plist`.
2. Run `cargo test -p own-domains-cli autostart`; confirm it fails (module missing).
3. Implement: pure string/path builders only, no process spawning.
4. Run the test; confirm it passes.
5. Run `cargo test -p own-domains-cli`; confirm nothing regressed.

Done when: entry contents are byte-exact by test without touching the host.

### Task 3: macOS apply/remove/status probes
Files:
- modify `crates/own-domains-cli/src/platform/autostart.rs` (add `#[cfg(target_os = "macos")]` functions with an injectable command runner)
- extend tests from Task 2

Steps:
1. Write test with a fake runner: `enable` writes the plist under a temp HOME and runs `launchctl bootstrap gui/<uid> <plist>`; `disable` runs `bootout` and removes the plist; `is_enabled` true only when plist exists AND `launchctl print` succeeds.
2. Run `cargo test -p own-domains-cli autostart`; confirm new assertions fail.
3. Implement: runner trait defaulting to `std::process::Command`; uid via `libc::getuid` (already a CLI dep: check `Cargo.toml` for libc).
4. Run the test; confirm it passes.
5. Run `cargo test -p own-domains-cli`; confirm nothing regressed.

Done when: macOS entry lifecycle is covered with a fake runner.

### Task 4: Linux systemd user unit apply/remove/status probes
Files:
- modify `crates/own-domains-cli/src/platform/autostart.rs`
- extend tests

Steps:
1. Write test with a fake runner + temp HOME/XDG_CONFIG_HOME: `enable` writes `~/.config/systemd/user/own-domains-daemon.service`, runs `daemon-reload` then `enable`; `disable` runs `disable` and removes the unit; `is_enabled` shells `systemctl --user is-enabled` and parses `enabled`.
2. Run the test; confirm it fails.
3. Implement: same runner trait; honor `XDG_CONFIG_HOME`.
4. Run the test; confirm it passes.
5. Run `cargo test -p own-domains-cli`; confirm nothing regressed.

Done when: Linux entry lifecycle is covered with a fake runner.

### Task 5: `autostart` CLI subcommand wiring
Files:
- modify `crates/own-domains-cli/src/command.rs` (`CliCommand::Autostart { action: AutostartAction }`, live + offline paths, text + `--json` render)

Steps:
1. Write test: offline `enable` in a temp state dir sets `launchOnLogin` (via temp HOME so no host mutation — runner must be injectable or env-redirectable); `status --json` reports `{ "launchOnLogin": true, "cliEntry": "...", "appEntry": "..." }`; unknown action rejected by clap.
2. Run `cargo test -p own-domains-cli autostart`; confirm it fails.
3. Implement: live path reads revision via `List` then `UpdateAutostart`, then syncs OS entry; offline path uses in-process `DaemonState`; status never mutates.
4. Run the test; confirm it passes.
5. Run `cargo test -p own-domains-cli`; confirm nothing regressed.

Done when: `autostart enable|disable|status` works live and offline with no host side effects under temp HOME.

### Task 6: Docs + full verification
Files:
- modify `docs/cli.md` (autostart section: separate entries, shared flag, double-launch safety, Windows pending)

Steps:
1. Run `cargo test --workspace`.
2. Run `cargo fmt --check` on touched packages; `cargo check --workspace --all-targets`.
3. Run `pnpm test` (protocol untouched, but confirms no fixture drift).
4. Manually on macOS: `own-domains autostart enable && own-domains autostart status`, confirm plist + `launchctl print`, then `disable` cleans up.
5. Propose commit message; wait for approval.

Done when: all suites green and manual macOS pass recorded (or explicitly deferred).
