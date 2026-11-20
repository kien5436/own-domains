use own_domains_core::{DomainService, SettingsStore};
use own_domains_daemon::{DaemonState, IpcServer, ProcessLock};
use own_domains_protocol::Endpoint;
use std::{path::PathBuf, sync::Arc};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let mut state_dir = PathBuf::from(".own-domains");
    let mut socket = None;
    let mut pipe = None;
    let mut resources = None;
    let mut sidecars = None;
    let mut settings_only = false;
    let mut pf_heal = false;
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--state-dir" => {
                state_dir = PathBuf::from(args.next().ok_or("--state-dir requires a path")?)
            }
            "--socket" => {
                socket = Some(PathBuf::from(
                    args.next().ok_or("--socket requires a path")?,
                ))
            }
            "--pipe" => pipe = Some(args.next().ok_or("--pipe requires a name")?),
            "--resources" => {
                resources = Some(PathBuf::from(
                    args.next().ok_or("--resources requires a path")?,
                ))
            }
            "--sidecars" => {
                sidecars = Some(PathBuf::from(
                    args.next().ok_or("--sidecars requires a path")?,
                ))
            }
            "--settings-only" => settings_only = true,
            "--pf-heal" => pf_heal = true,
            other => return Err(format!("unknown option: {other}").into()),
        }
    }
    // One-shot privileged self-heal, invoked only by the root LaunchDaemon
    // installed with setup. Never user-facing: persistent failure is fixed
    // by shipping an app update, not by user action.
    if pf_heal {
        return pf_heal_once();
    }
    let endpoint = match (socket, pipe) {
        (Some(_), Some(_)) => return Err("use either --socket or --pipe".into()),
        (_, Some(name)) => Endpoint::named_pipe(name)?,
        (Some(path), None) => Endpoint::unix(path),
        (None, None) => Endpoint::default_for_state_dir(&state_dir)?,
    };
    let _lock = ProcessLock::acquire(&state_dir)?;
    let runtime = own_domains_daemon::platform::runtime_backend(
        &state_dir,
        resources,
        sidecars,
        settings_only,
    )?;
    let state = Arc::new(DaemonState::new(
        DomainService::new(SettingsStore::new(&state_dir)),
        runtime,
    ));
    let server = IpcServer::bind(&endpoint, state)?;
    install_shutdown_signals(endpoint)?;
    server.run()?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn pf_heal_once() -> Result<(), Box<dyn std::error::Error>> {
    use own_domains_daemon::platform::macos::{
        apply_repair, verify_http_redirect, SystemSetupHost,
    };
    use std::net::Ipv4Addr;

    match apply_repair(&SystemSetupHost, &|| {
        verify_http_redirect(Ipv4Addr::LOCALHOST, 80, "setup.own")
    }) {
        Ok(false) => Ok(()),
        Ok(true) => {
            println!("pf self-heal: detached anchor reloaded");
            Ok(())
        }
        Err(error) => Err(format!("pf self-heal failed: {}", error.message).into()),
    }
}

#[cfg(not(target_os = "macos"))]
fn pf_heal_once() -> Result<(), Box<dyn std::error::Error>> {
    Err("--pf-heal is only supported on macOS".into())
}

#[cfg(unix)]
fn install_shutdown_signals(endpoint: Endpoint) -> std::io::Result<()> {
    use std::sync::atomic::{AtomicI32, Ordering};

    static SIGNAL_WRITE_FD: AtomicI32 = AtomicI32::new(-1);

    extern "C" fn handle_termination(_signal: libc::c_int) {
        let fd = SIGNAL_WRITE_FD.load(Ordering::Relaxed);
        if fd < 0 {
            return;
        }
        let byte = 1_u8;
        unsafe {
            libc::write(fd, (&byte as *const u8).cast(), 1);
        }
    }

    let mut pipe = [0_i32; 2];
    if unsafe { libc::pipe(pipe.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    SIGNAL_WRITE_FD.store(pipe[1], Ordering::SeqCst);
    unsafe {
        libc::signal(
            libc::SIGTERM,
            handle_termination as *const () as libc::sighandler_t,
        );
        libc::signal(
            libc::SIGINT,
            handle_termination as *const () as libc::sighandler_t,
        );
    }
    std::thread::spawn(move || {
        let mut byte = [0_u8; 1];
        loop {
            let read = unsafe { libc::read(pipe[0], byte.as_mut_ptr().cast(), 1) };
            if read <= 0 {
                return;
            }
            IpcServer::request_shutdown(&endpoint);
        }
    });
    Ok(())
}

// Console events arrive on an OS-owned thread, so the handler only spawns the
// pipe Stop request and returns: never block the handler itself. Named pipes
// leave no filesystem residue, so even an abrupt exit releases the name.
#[cfg(windows)]
fn install_shutdown_signals(endpoint: Endpoint) -> std::io::Result<()> {
    use std::sync::OnceLock;
    use windows::{
        core::BOOL,
        Win32::{
            Foundation::{FALSE, TRUE},
            System::Console::{
                SetConsoleCtrlHandler, CTRL_BREAK_EVENT, CTRL_CLOSE_EVENT, CTRL_C_EVENT,
                CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT,
            },
        },
    };

    static ENDPOINT: OnceLock<Endpoint> = OnceLock::new();
    let _ = ENDPOINT.set(endpoint);

    unsafe extern "system" fn handle_console_event(event: u32) -> BOOL {
        match event {
            CTRL_C_EVENT | CTRL_BREAK_EVENT | CTRL_CLOSE_EVENT | CTRL_LOGOFF_EVENT
            | CTRL_SHUTDOWN_EVENT => {
                if let Some(saved) = ENDPOINT.get() {
                    let owned = saved.clone();
                    std::thread::spawn(move || IpcServer::request_shutdown(&owned));
                }
                TRUE
            }
            _ => FALSE,
        }
    }

    unsafe { SetConsoleCtrlHandler(Some(handle_console_event), true) }
        .map_err(|error| std::io::Error::other(error.message()))?;
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn install_shutdown_signals(_endpoint: Endpoint) -> std::io::Result<()> {
    Ok(())
}
