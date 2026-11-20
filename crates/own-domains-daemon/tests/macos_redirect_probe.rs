use own_domains_daemon::probe::{HttpReadinessProbe, ReadinessProbe};
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, Shutdown, TcpListener},
    thread,
    time::Duration,
};

fn serve_once(listener: TcpListener, status: u16) {
    thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            let body = b"ok";
            let _ = write!(
                stream,
                "HTTP/1.1 {status} x\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
            );
            let _ = body;
            let _ = stream.shutdown(Shutdown::Write);
            thread::sleep(Duration::from_millis(200));
        }
    });
}

#[test]
fn redirect_probe_succeeds_when_http_responds_through_redirect() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    serve_once(listener, 200);
    let probe = HttpReadinessProbe::new(
        Ipv4Addr::LOCALHOST,
        port,
        "setup.own",
        "/",
        200,
        Duration::from_secs(1),
    );
    let result = probe.check();
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn redirect_probe_fails_when_port_refused() {
    // Bind then drop to get a free port that refuses.
    let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let probe = HttpReadinessProbe::new(
        Ipv4Addr::LOCALHOST,
        port,
        "setup.own",
        "/",
        200,
        Duration::from_millis(300),
    );
    let err = probe.check().expect_err("refused port must fail");
    assert!(err.contains("HTTP connection failed"), "{err}");
}
