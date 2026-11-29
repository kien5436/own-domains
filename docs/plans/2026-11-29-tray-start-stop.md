# Tray Menu Start/Stop Plan

## Goal
Single tray toggle `Start routing` ↔ `Stop routing` driving the existing daemon `Start`/`Stop` path; label reflects runtime status via snapshot probe + `RuntimeChanged` events; failure restores the window with `desktop-error`.

## Constraints
- Reuse `Host::start` / `Host::stop`, `DesktopLifecycle`, `handle_menu_action`, `host.report` — no new IPC messages.
- Pure label/routing decision lives in `lifecycle.rs` (unit-testable without Tauri); Tauri wiring only in `shell.rs` (`desktop` feature).
- Daemon absent / unreachable counts as stopped (label `Start routing`).

## Out of Scope
- Autostart/login item, tray i18n, dashboard UI changes, new protocol messages.

## Verification Commands
- test: `cargo test -p own-domains-desktop`
- lint: `cargo fmt --check && cargo clippy -p own-domains-desktop --all-targets -- -D warnings`
- build: `cargo check -p own-domains-desktop --features desktop`

### Task 1: Routing label + toggle decision in lifecycle.rs

Files:
- modify `crates/own-domains-desktop/src/lifecycle.rs`
- modify `crates/own-domains-desktop/tests/lifecycle.rs`

Steps:
1. Write test: `routing_label` returns `"Stop routing"` for `Running|Starting|Degraded`, `"Start routing"` for `Stopped|Stopping|Error`; `resolve_routing_action` maps active→`"stop"`, inactive→`"start"`; `handle_menu_action` routes the new `ROUTING_MENU_ID` to `backend.start` when inactive / `backend.stop` when active is NOT pure — so instead test that `ROUTING_MENU_ID` constant is `"routing"` and label helpers behave. Keep `handle_menu_action` unchanged in this task.
2. Run `cargo test -p own-domains-desktop --test lifecycle`; confirm it fails (missing helpers).
3. Implement: add `pub const ROUTING_MENU_ID: &str = "routing"`, `pub const START_ROUTING_LABEL / STOP_ROUTING_LABEL`, `pub fn routing_label(status) -> &'static str`, `pub fn is_routing_active(status) -> bool` over `own_domains_protocol::RuntimeStatus`.
4. Run the test; confirm it passes.
5. Run `cargo fmt --check`; confirm clean.

Done when: label decision is pure, tested, and daemon-absent defaults to `Start routing` by convention.

### Task 2: Tray toggle wiring in shell.rs

Files:
- modify `crates/own-domains-desktop/src/shell.rs`

Steps:
1. Write test: extend `tests/lifecycle.rs` — `handle_menu_action(ROUTING_MENU_ID, …)` currently returns `None`; assert desired behavior: with a `Fake` backend recording calls, routing action dispatches `start` (this test will fail until `handle_menu_action` handles the id). Note: active/inactive decision needs a status probe, so `shell.rs` owns probing; `lifecycle.rs` keeps a `handle_routing_action(backend, active: bool)` helper returning `start`/`stop` result.
2. Run `cargo test -p own-domains-desktop --test lifecycle`; confirm failure on unhandled id.
3. Implement: add `handle_routing_action`; wire `ROUTING_MENU_ID` in `handle_menu_action`; in `shell.rs` add `MenuItem` for routing toggle, `probe_runtime_status()` via `DesktopBridge::connect + Command::Snapshot` (absent daemon → `Stopped`), `update_routing_label(app)` setting item text, `dispatch_routing_action(app)` that probes then calls `host.start()`/`host.stop()` on a blocking thread and refreshes the label / reports errors via `host.report`.
4. Run the test; confirm passes.
5. Run `cargo check -p own-domains-desktop --features desktop`; confirm builds.

Done when: tray shows Show + Start/Stop toggle + Quit; clicking toggles routing and refreshes the label; failure restores window with error.

### Task 3: Status sync on startup and events

Files:
- modify `crates/own-domains-desktop/src/shell.rs`

Steps:
1. Write test: none new (Tauri runtime); verify manually via existing `tests/lifecycle.rs` pure helpers — document that live sync is covered by probe logic from Task 2.
2. Implement: call `update_routing_label` after tray build + after successful `host.start()` at setup; refresh label inside `daemon_subscribe` sink on `Event::RuntimeChanged` and inside `daemon_start`/`daemon_stop` commands after completion.
3. Run `cargo test -p own-domains-desktop`; confirm all pass.
4. Run `cargo fmt --check && cargo clippy -p own-domains-desktop --all-targets -- -D warnings`; confirm clean.

Done when: label is correct at launch, after dashboard Start/Stop, and after tray toggle; persists across menu reopen; `cargo test -p own-domains-desktop` green.
