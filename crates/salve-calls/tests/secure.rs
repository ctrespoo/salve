//! A conexão `wss://` precisa passar da configuração do TLS e sempre terminar em resposta.
#![cfg(windows)]

use futures_util::StreamExt;
use salve_calls::{CallEngine, Connect, ConnectionId, Engine, EngineEvent};
use std::{io::Read, net::TcpListener, sync::mpsc, thread, time::Duration};

#[test]
fn secure_connection_reaches_the_server_and_reports_failure() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("porta livre");
    let port = listener.local_addr().expect("endereço").port();
    let (seen, hello) = mpsc::channel();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut first = [0; 1];
            if stream.read_exact(&mut first).is_ok() {
                let _ = seen.send(first[0]);
            }
        }
    });

    let (engine, mut events) = Engine::new();
    engine.connect(Connect {
        connection: ConnectionId("sfu".into()),
        url: format!("wss://127.0.0.1:{port}"),
        token: "invalido".into(),
        publish: true,
        encrypted: false,
    });
    let failure = futures_executor::block_on(async {
        loop {
            match events.next().await {
                Some(EngineEvent::Disconnected { failure, .. }) => break failure,
                Some(_) => {}
                None => panic!("o motor parou"),
            }
        }
    });
    assert!(failure.is_some());
    // 0x16: registro de handshake TLS.
    assert_eq!(hello.recv_timeout(Duration::from_secs(1)), Ok(0x16));
}
