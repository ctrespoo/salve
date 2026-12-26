//! Cliente Windows sem janela para o teste de chamadas (`tests/calls/run.mjs`).
//! Uso: `call_client <provedor> <pasta de dados>`; pedidos chegam por linhas em stdin.

#[cfg(windows)]
mod call_common;

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use salve_core::{CallSetup, Config, DefaultChannels, DpapiSecrets, OAuthRedirect};
    use std::{io::BufRead, path::PathBuf, sync::Arc, sync::mpsc, time::Duration};

    let mut args = std::env::args().skip(1);
    let server = args.next().ok_or("informe o provedor")?;
    let dir = PathBuf::from(args.next().ok_or("informe a pasta de dados")?);
    let (engine, events) = salve_calls::Engine::new();
    let connected = salve_core::start(Config {
        app_name: "Salve (teste)".into(),
        client_uri: "https://salve.example/".parse()?,
        device_name: "Salve teste".into(),
        data_dir: dir.join("stores"),
        secrets: Arc::new(DpapiSecrets::new(dir.join("secrets"))),
        redirect: OAuthRedirect::Loopback,
        default_channels: DefaultChannels::default(),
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
    // Soltar o núcleo é como fechar o aplicativo: ele sai da chamada antes de parar.
    drop(client);
    std::thread::sleep(Duration::from_secs(3));
    Ok(())
}
