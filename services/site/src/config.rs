use anyhow::{Context, Result};
use std::{env, path::PathBuf};

/// Configuração lida do ambiente.
#[derive(Clone, Debug)]
pub struct Config {
    /// `SALVE_PORT`
    pub port: u16,
    /// `SALVE_WEB_DIR`: `index.html` e `assets/`.
    pub web_dir: PathBuf,
    /// `SALVE_RELEASES_DIR`: instalador e feed, publicados em `/releases/`.
    pub releases_dir: PathBuf,
    /// `SALVE_CSP_CONNECT_EXTRA`: origens a mais em `connect-src`, separadas por espaço.
    /// Serve para um homeserver local em `http://` durante o desenvolvimento.
    pub connect_extra: String,
}

impl Config {
    /// # Errors
    /// `SALVE_PORT` que não seja um número de porta.
    pub fn from_env() -> Result<Self> {
        let var = |name: &str, default: &str| {
            env::var(name).ok().filter(|value| !value.is_empty()).unwrap_or_else(|| default.to_owned())
        };
        let port = var("SALVE_PORT", "8080");
        Ok(Self {
            port: port.parse().with_context(|| format!("SALVE_PORT inválida: {port}"))?,
            web_dir: var("SALVE_WEB_DIR", "/srv/web").into(),
            releases_dir: var("SALVE_RELEASES_DIR", "/srv/releases").into(),
            connect_extra: var("SALVE_CSP_CONNECT_EXTRA", ""),
        })
    }
}
