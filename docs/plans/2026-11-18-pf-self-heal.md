# PF Self-Heal Plan

## Goal
Detached pf anchor self-repairs via root LaunchDaemon; doctor diagnoses cause without admin; app never surfaces pf to users.

## Constraints
- No new prod deps without approval. `libc` already in CLI + daemon.
- macOS only. No platform branches outside daemon/host adapter.
- Users see neutral status only; codes stay in doctor/logs.

## Out of Scope
- HTTPS for tls:false mappings. TLS-off unreachable is expected.
- Windows/Linux changes.

## Verification Commands
- test: `cargo test -p own-domains-daemon --test macos_host`
- test: `cargo test -p own-domains-daemon --test macos_setup`
- test: `cargo test -p own-domains-daemon`
- lint: `pnpm run lint`
- build: `cargo test --workspace`

### Task 1: Redirect probe primitive
Files:
- create `crates/own-domains-daemon/src/platform/macos/redirect_probe.rs`
- modify `crates/own-domains-daemon/src/platform/macos.rs` (module decl)
- create `crates/own-domains-daemon/tests/macos_redirect_probe.rs`

Steps:
1. Write test: loopback TCP probe to fake listener with Host setup.own returns Ok; refused port returns Err naming port.
2. Run `cargo test -p own-domains-daemon --test macos_redirect_probe`; confirm fail (no module).
3. Implement: `RedirectProbe{host,port,host_header,expected:[200,404]}` + `check()` via TcpStream + minimal HTTP/1.0 GET, 1s timeout.
4. Run test; confirm pass.
5. Run `cargo test -p own-domains-daemon --test macos_host`; confirm no regression.

Done when: probe Ok on live listener, Err on refused.

### Task 2: Doctor probes instead of pfctl text
Files:
- modify `crates/own-domains-daemon/src/platform/macos/host.rs` (`inspect_pf`)
- modify `crates/own-domains-daemon/tests/macos_host.rs`

Steps:
1. Write test: fake commands return non-empty pfctl nat output AND probe port refused -> diagnostic code `pfRedirectInactive` error; no `pfAnchorUnverifiable` when permission denied but probe passes.
2. Run `cargo test -p own-domains-daemon --test macos_host pf_redirect`; fail.
3. Implement: `inspect_pf(&settings)` runs RedirectProbe to 127.0.0.1:80 Host setup.own + LAN:80; on fail push `pfRedirectInactive` error with developer remedy; keep pfctl output as detail only.
4. Run test pass + full macos_host suite.

Done when: detached anchor (rules listed, traffic dead) errors; healthy probe passes with no warning.

### Task 3: sudo doctor bypasses daemon
Files:
- modify `crates/own-domains-cli/src/command.rs`
- create `crates/own-domains-cli/tests/doctor_euid.rs` (or unit test in command.rs)

Steps:
1. Write test for `fn doctor_prefers_in_process(euid: u32) -> bool` (true iff euid==0).
2. Run `cargo test -p own-domains-cli`; fail.
3. Implement: euid check via `libc::geteuid()`; if root, call `offline_diagnostics` directly.
4. Tests pass.

Done when: `sudo own-domains doctor` never reports permission-denied warning.

### Task 4: setup final_probe uses traffic
Files:
- modify `crates/own-domains-daemon/src/platform/macos/setup.rs` (`final_probe`)
- modify `crates/own-domains-daemon/tests/macos_setup.rs`

Steps:
1. Write test: fake host with files correct + pfctl ok but probe refused -> apply_setup Err.
2. Run macos_setup test; fail.
3. Implement: final_probe runs RedirectProbe (injectable via trait or host method) after pfctl checks.
4. Pass.

Done when: setup cannot succeed while redirects dead.

### Task 5: hidden pf-heal one-shot + LaunchDaemon artifact (no user-facing repair)

Steps:
1. Test: `apply_repair` reloads pf only when the injected probe fails.
2. Daemon `--pf-heal` flag runs `apply_repair` with the live probe; healthy → silent exit 0.
3. Plist invokes `own-domains-daemon --pf-heal`, never the user CLI.
   Trigger is event-driven only: `RunAtLoad` + `WatchPaths` on
   `/etc/pf.conf` and the anchor file. No `StartInterval` polling.
4. Install includes plist (manifest-tracked), uninstall removes it + bootout.

Done when: heal fixes detached anchor automatically; no `repair` subcommand exists.
