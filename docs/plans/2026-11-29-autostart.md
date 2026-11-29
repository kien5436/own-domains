# Auto-start at Tray Plan

## Goal
Desktop app launches minimized to tray on OS login with a Settings toggle; toggle persists in daemon `Settings.extra.launchOnLogin` and controls the OS login item via `tauri-plugin-autostart`. Autostart launches hide the window and ensure routing starts. macOS verified; Linux/Windows documented as pending.

## Constraints
- Use `tauri-plugin-autostart` (user decision), not manual LaunchAgent/systemd/registry code.
- Persist toggle in daemon settings `extra.launchOnLogin` (user decision) via a new `UpdateAutostart` command; bump protocol to v3 on both sides.
- Work on `feat/autostart-tray`; do not commit without approval; no new prod deps without approval (plugin approval already given in brainstorming answers).
- Pre-existing dirty deletions (`PLAN.md`, `docs/superpowers/*`) are untouched.

## Out of Scope
- Linux/Windows verification (document only).
- Encrypted-DNS, manual-launch window behavior changes.

## Verification Commands
- test: `pnpm test` (vitest, web)
- test: `cargo test --workspace` (rust; desktop tests need no GUI)
- lint: `pnpm run lint`
- build: `pnpm run typecheck`
- build: `cargo check --workspace --all-targets` (plugin wiring; full Tauri bundle is manual)

### Task 1: Core autostart helper on Settings
Files:
- modify `crates/own-domains-core/src/model.rs`
- create `crates/own-domains-core/tests/autostart.rs` (or inline `#[cfg(test)]` in model.rs if tests dir pattern differs)

Steps:
1. Write test: `Settings::default().launch_on_login()` is false; round-trip true/false through `set_launch_on_login` preserving other `extra` keys and serde `launchOnLogin` key.
2. Run `cargo test -p own-domains-core launch_on_login`; confirm it fails (methods missing).
3. Implement: `LAUNCH_ON_LOGIN_KEY = "launchOnLogin"` + `launch_on_login()` / `set_launch_on_login()` on `Settings` using `extra` map.
4. Run the test; confirm it passes.
5. Run `cargo test -p own-domains-core`; confirm nothing regressed.

Done when: helper round-trips and preserves unrelated `extra` entries.

### Task 2: Protocol + service UpdateAutostart (v3)
Files:
- modify `crates/own-domains-protocol/src/message.rs` (add `Command::UpdateAutostart { enabled, expected_revision }`, bump `PROTOCOL_VERSION` 2 -> 3)
- modify `crates/own-domains-core/src/service.rs` (add `set_launch_on_login`)
- modify `crates/own-domains-core/src/lib.rs` (re-export if needed)
- extend test from Task 1 or `crates/own-domains-core/tests/service_autostart.rs`

Steps:
1. Write test: `update_network` preserves `launchOnLogin=true`; new `set_launch_on_login(true, rev)` bumps revision, sets flag, rejects stale revision.
2. Run `cargo test -p own-domains-core autostart`; confirm it fails.
3. Implement: service method via `mutate`, preserving mappings/network; protocol variant + version bump.
4. Run the test; confirm it passes.
5. Run `cargo test -p own-domains-core -p own-domains-protocol`; confirm nothing regressed.

Done when: revision-guarded autostart mutation works and survives unrelated network updates.

### Task 3: Daemon + client passthrough
Files:
- modify daemon command handler (find `UpdateNetwork` arm in `crates/own-domains-daemon/src/`) to handle `UpdateAutostart`
- modify `crates/own-domains-client/src/lib.rs` if it wraps commands
- extend daemon test for the new arm

Steps:
1. Write test: daemon `handle(UpdateAutostart{enabled:true})` returns settings with flag set and emits settings-changed.
2. Run `cargo test -p own-domains-daemon autostart`; confirm it fails.
3. Implement: route to `DomainService::set_launch_on_login`, same mutation/apply path as `UpdateNetwork` (no proxy reload needed).
4. Run the test; confirm it passes.
5. Run `cargo test -p own-domains-daemon -p own-domains-client`; confirm nothing regressed.

Done when: end-to-end command persists the flag through the daemon.

### Task 4: Desktop autostart decision logic (no plugin yet)
Files:
- create `crates/own-domains-desktop/src/autostart.rs`
- modify `crates/own-domains-desktop/src/lib.rs` (add `pub mod autostart;`)
- create `crates/own-domains-desktop/tests/autostart.rs`

Steps:
1. Write test: `is_autostart_launch(args)` true for `--autostart`/`--autostart-hidden`/Tauri login hint, false otherwise; `sync_desired_state(os_enabled, settings_enabled)` returns `Enable`/`Disable`/`Noop`.
2. Run `cargo test -p own-domains-desktop autostart`; confirm it fails.
3. Implement: pure functions only (no Tauri dependency) so tests run headless.
4. Run the test; confirm it passes.
5. Run `cargo test -p own-domains-desktop`; confirm nothing regressed.

Done when: launch detection + sync decision are unit-tested without GUI.

### Task 5: Plugin wiring + hide-on-autostart + commands
Files:
- modify `crates/own-domains-desktop/Cargo.toml` (add `tauri-plugin-autostart = "2"` under `desktop` feature + optional dep)
- modify `crates/own-domains-desktop/src/shell.rs` (plugin init, `desktop_autostart_get/set` commands, hide window + ensure routing when autostart launch)
- modify `crates/own-domains-desktop/tauri.conf.json` if plugin requires config

Steps:
1. Write test: extend Task 4 tests — `resolve_startup_visibility(autostart_launch=true)` yields hidden; command handler maps plugin error to `BridgeError::Transport`.
2. Run `cargo test -p own-domains-desktop autostart`; confirm new assertions fail.
3. Implement: `tauri_plugin_autostart::init`, `Manager::autostart()` enable/disable/is_enabled in commands, `configuration()` parses `--autostart`, setup hides main window and spawns `host.start()` when autostart-detected.
4. Run the test; confirm it passes.
5. Run `cargo check --workspace --all-targets`; confirm it compiles.

Done when: OS login item is controllable via commands and autostart launches start hidden with routing.

### Task 6: Web Settings toggle
Files:
- modify `src/shared/types.ts` (document `launchOnLogin` in `Settings` extra / add optional field if pattern allows)
- modify `src/web/lib/native-protocol.ts` (`NATIVE_PROTOCOL_VERSION = 3`, add `updateAutostart` command + result mapping)
- modify `src/web/app/NativeApp.tsx` (Settings section toggle wired to `desktop_autostart_get/set` + daemon `updateAutostart`)
- create `tests/web/AutostartToggle.test.tsx`

Steps:
1. Write test: toggle renders current state, invokes set on change, shows error on failure.
2. Run `pnpm vitest run tests/web/AutostartToggle.test.tsx`; confirm it fails.
3. Implement: minimal toggle in settings section reusing existing button styles; persist via daemon then sync OS plugin, or OS then daemon — pick daemon-first so revision conflict surfaces before OS change.
4. Run the test; confirm it passes.
5. Run `pnpm test` and `pnpm run typecheck`; confirm nothing regressed.

Done when: user can flip launch-on-login from Settings and the change survives reload.

### Task 7: Full verification + docs
Files:
- modify `docs/setup.md` or platform doc (one paragraph: macOS verified, Linux/Windows pending)
- no code changes unless verification finds regressions

Steps:
1. Run `pnpm test`, `pnpm run lint`, `pnpm run typecheck`.
2. Run `cargo test --workspace`.
3. Run `cargo check --workspace --all-targets`.
4. Manually verify on macOS: enable toggle, confirm login item appears, reboot/relogin or `open -a`, confirm tray-only start; disable removes it.
5. Record results in the task-loop summary; propose commit message and wait for approval.

Done when: all suites green (or failures reported with evidence) and macOS behavior confirmed.
