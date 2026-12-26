use anyhow::{Context, Result};
use salve_site::{Config, router};
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream},
    time::Duration,
};

/// `salve-site` serve o site; `salve-site health` é o healthcheck da imagem, que não tem `curl`.
fn main() -> Result<()> {
    let config = Config::from_env()?;
    match std::env::args().nth(1).as_deref() {
        None => serve(config),
        Some("health") => check_health(config.port),
        Some(other) => anyhow::bail!("argumento desconhecido: {other}"),
    }
}

fn check_health(port: u16) -> Result<()> {
    let timeout = Duration::from_secs(2);
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&address, timeout).context("servidor fora do ar")?;
    stream.set_read_timeout(Some(timeout))?;
    stream.write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")?;
    let mut status = [0; 12];
    stream.read_exact(&mut status)?;
    anyhow::ensure!(&status == b"HTTP/1.1 200", "resposta inesperada de /healthz");
    Ok(())
}

#[tokio::main]
async fn serve(config: Config) -> Result<()> {
    let app = router(&config)?;
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, config.port))
        .await
        .with_context(|| format!("não foi possível escutar na porta {}", config.port))?;
    println!("salve-site na porta {}", config.port);
    axum::serve(listener, app).with_graceful_shutdown(shutdown()).await.context("servidor interrompido")
}

async fn shutdown() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut terminate) => {
                tokio::select! {
                    _ = terminate.recv() => {}
                    _ = tokio::signal::ctrl_c() => {}
                }
            }
            Err(error) => eprintln!("sem SIGTERM: {error}"),
        }
    }
    #[cfg(not(unix))]
    if let Err(error) = tokio::signal::ctrl_c().await {
        eprintln!("sem Ctrl+C: {error}");
    }
}
