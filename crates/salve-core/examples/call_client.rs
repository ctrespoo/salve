//! Headless Windows client for `tests/calls/run.mjs`. Run `call_client <provider> <data-directory>` and
//! send one command per line on stdin.

#[cfg(windows)]
mod call_common;

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use salve_core::{CallSetup, Config, DpapiSecrets, OAuthRedirect};
    use std::{io::BufRead, path::PathBuf, sync::Arc, sync::mpsc, time::Duration};

    let mut args = std::env::args().skip(1);
    let server = args.next().ok_or("provide a homeserver")?;
    let dir = PathBuf::from(args.next().ok_or("provide a data directory")?);
    let (engine, events) = salve_calls::Engine::new();
    let connected = salve_core::start(Config {
        app_name: "Salve (teste)".into(),
        client_uri: "https://salve.example/".parse()?,
        device_name: "Salve test".into(),
        data_dir: dir.join("stores"),
        secrets: Arc::new(DpapiSecrets::new(dir.join("secrets"))),
        redirect: OAuthRedirect::Loopback,
        privacy: Default::default(),
        calls: Some(CallSetup { engine: Box::new(engine), events }),
    });
    let mut client = call_common::Client::new(connected, server);
    let (lines, input) = mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if lines.send(line).is_err() {
                break;
            }
        }
    });
    loop {
        match input.recv_timeout(Duration::from_millis(100)) {
            Ok(line) if line == "quit" => break,
            Ok(line) => client.command(&line),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        for event in client.poll() {
            println!("{event}");
        }
    }
    // Dropping the core leaves the call before shutdown, as closing the app would.
    drop(client);
    std::thread::sleep(Duration::from_secs(3));
    Ok(())
}
