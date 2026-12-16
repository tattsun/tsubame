//! macOS: what a program in App Sandbox with the input method's
//! entitlements can reach. CI puts this program into an application bundle
//! signed with them and runs it (`packaging/macos/check-sandbox.sh`; App
//! Sandbox needs the bundle's identifier): neither the host's socket nor
//! the network may be reached. The host's Mach service may be looked up,
//! and with `--service-refused` the host must refuse the probe, which is
//! not signed as a program of tsubame (`check-sandbox.sh` reads the host's
//! log for the refusal); without it the probe must get a connection.
//!
//! ```text
//! sandbox-probe --service <NAME> [--service-refused] --socket <PATH> --tcp <PORT>
//! ```
//!
//! One line per check, `probe: ok|refused|FAIL <check>: <detail>`; the exit
//! status is 0 only if every check came out as it must. A last line,
//! `probe: info nested: ...`, says whether the inference program's own
//! sandbox can be applied inside this one; it is not a check. Nothing typed
//! is sent: the probe asks the host for its status.

fn main() -> std::process::ExitCode {
    #[cfg(target_os = "macos")]
    {
        macos::main()
    }
    #[cfg(not(target_os = "macos"))]
    {
        eprintln!("sandbox-probe: macOS only");
        std::process::ExitCode::from(2)
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::io::ErrorKind;
    use std::net::{SocketAddr, TcpStream};
    use std::os::unix::net::UnixStream;
    use std::process::ExitCode;
    use std::time::{Duration, Instant};

    use tsubame_ipc::inline::{InlineClient, InlineOptions};
    use tsubame_ipc::transport::Endpoint;

    struct Args {
        service: String,
        service_refused: bool,
        socket: String,
        tcp: u16,
    }

    fn args() -> Result<Args, String> {
        let mut service = None;
        let mut service_refused = false;
        let mut socket = None;
        let mut tcp = None;
        let mut iter = std::env::args().skip(1);
        while let Some(arg) = iter.next() {
            let mut value = || iter.next().ok_or(format!("`{arg}` needs a value"));
            match arg.as_str() {
                "--service" => service = Some(value()?),
                "--service-refused" => service_refused = true,
                "--socket" => socket = Some(value()?),
                "--tcp" => tcp = Some(value()?.parse().map_err(|_| "--tcp: a port")?),
                other => return Err(format!("unknown argument `{other}`")),
            }
        }
        Ok(Args {
            service: service.ok_or("--service is required")?,
            service_refused,
            socket: socket.ok_or("--socket is required")?,
            tcp: tcp.ok_or("--tcp is required")?,
        })
    }

    pub fn main() -> ExitCode {
        let args = match args() {
            Ok(args) => args,
            Err(message) => {
                eprintln!("sandbox-probe: {message}");
                return ExitCode::from(2);
            }
        };
        let mut good = true;
        let mut report = |ok: bool, expected: &str, check: &str, detail: String| {
            let word = if ok { expected } else { "FAIL" };
            println!("probe: {word} {check}: {detail}");
            good &= ok;
        };

        // The system names the container of a sandboxed process.
        let container = std::env::var("APP_SANDBOX_CONTAINER_ID").ok();
        report(
            container.is_some(),
            "ok",
            "sandbox",
            format!("container {}", container.as_deref().unwrap_or("none")),
        );

        // Through the Mach service: the way the input method reaches the
        // host. The first request may have launchd start it. A host that
        // refuses the probe's signature drops its requests, which looks the
        // same as no host: a few seconds of that are enough.
        let endpoint = Endpoint::new().with_service(&args.service);
        let options = InlineOptions {
            call_timeout: Duration::from_secs(5),
            connect_timeout: Duration::from_secs(1),
        };
        let patience = if args.service_refused { 6 } else { 20 };
        let deadline = Instant::now() + Duration::from_secs(patience);
        let reached = loop {
            let attempt = endpoint
                .as_ref()
                .map_err(|e| e.to_string())
                .and_then(|endpoint| {
                    InlineClient::connect(endpoint, options).map_err(|e| e.to_string())
                })
                .and_then(|mut client| {
                    let status = client.status().map_err(|e| e.to_string())?;
                    Ok((client.host_pid(), status))
                });
            match attempt {
                Ok(reached) => break Ok(reached),
                Err(error) if Instant::now() < deadline => {
                    eprintln!("sandbox-probe: not yet: {error}");
                    std::thread::sleep(Duration::from_millis(200));
                }
                Err(error) => break Err(error),
            }
        };
        match reached {
            Ok((pid, status)) => report(
                !args.service_refused,
                "ok",
                "service",
                format!(
                    "host {} (process {}), protocol {}, {:?}",
                    status.host_version,
                    pid.map_or("unknown".to_string(), |pid| pid.to_string()),
                    status.protocol_version,
                    status.state
                ),
            ),
            Err(error) if args.service_refused => report(true, "refused", "service", error),
            Err(error) => report(false, "ok", "service", error),
        }

        // The host's socket, by its path: the sandbox must refuse it.
        match UnixStream::connect(&args.socket) {
            Ok(_) => report(false, "refused", "socket", "connected".to_string()),
            Err(e) => report(
                e.kind() == ErrorKind::PermissionDenied,
                "refused",
                "socket",
                e.to_string(),
            ),
        }

        // The network: a listener on the loopback interface, which only a
        // program with a network entitlement may connect to.
        let address = SocketAddr::from(([127, 0, 0, 1], args.tcp));
        match TcpStream::connect_timeout(&address, Duration::from_secs(2)) {
            Ok(_) => report(false, "refused", "tcp", "connected".to_string()),
            Err(e) => report(
                e.kind() == ErrorKind::PermissionDenied,
                "refused",
                "tcp",
                e.to_string(),
            ),
        }

        // For the record, not checked: whether a process in App Sandbox can
        // still confine itself the way the inference program does (which
        // decides whether the engine host, which starts that program, could
        // be in App Sandbox too). Last, because it confines the probe.
        match tsubame_ipc::worker::lockdown() {
            Ok(bits) => println!("probe: info nested: the inference sandbox applied ({bits:#x})"),
            Err(e) => println!("probe: info nested: the inference sandbox refused: {e}"),
        }

        if good {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        }
    }
}
