//! Regras de confiança do feed de atualização.
//!
//! O Velopack confere os pacotes pelo SHA-256 do próprio feed, então a autenticidade depende da
//! assinatura do feed. O comentário assinado (`app=<id> channel=<canal>`) impede reaproveitar o
//! feed de outro aplicativo ou canal.

use minisign_verify::{PublicKey, Signature};
use serde::Deserialize;
use thiserror::Error;
use url::{Host, Url};

/// Teto do `releases.<canal>.json`.
pub const MAX_FEED_BYTES: u64 = 4 * 1024 * 1024;
/// Teto de um pacote anunciado pelo feed.
pub const MAX_PACKAGE_BYTES: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum FeedError {
    #[error("endereço de atualização inválido: {0}")]
    Url(String),
    #[error("chave pública inválida: {0}")]
    PublicKey(minisign_verify::Error),
    #[error("assinatura do feed inválida: {0}")]
    Signature(minisign_verify::Error),
    #[error("feed assinado para '{found}', esperado '{expected}'")]
    Audience { found: String, expected: String },
    #[error("feed ilegível: {0}")]
    Json(#[from] serde_json::Error),
    #[error("entrada recusada no feed: '{0}'")]
    Entry(String),
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Feed {
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Asset {
    package_id: String,
    file_name: String,
    #[serde(rename = "SHA256", default)]
    sha256: String,
    size: u64,
}

/// Comentário assinado que vincula o feed ao aplicativo e ao canal.
pub fn trusted_comment(app_id: &str, channel: &str) -> String {
    format!("app={app_id} channel={channel}")
}

/// Confere assinatura, destinatário e entradas. Devolve o JSON já confiável, sem BOM.
///
/// # Errors
/// Qualquer divergência: o feed inteiro é recusado.
pub fn verify_feed<'a>(
    feed: &'a [u8],
    signature: &str,
    public_key: &str,
    app_id: &str,
    channel: &str,
) -> Result<&'a str, FeedError> {
    let key = PublicKey::from_base64(public_key.trim()).map_err(FeedError::PublicKey)?;
    let signature = Signature::decode(signature).map_err(FeedError::Signature)?;
    key.verify(feed, &signature, false).map_err(FeedError::Signature)?;

    let expected = trusted_comment(app_id, channel);
    if signature.trusted_comment() != expected {
        return Err(FeedError::Audience { found: signature.trusted_comment().to_owned(), expected });
    }

    let text = std::str::from_utf8(feed).map_err(|_| FeedError::Entry("texto fora de UTF-8".to_owned()))?;
    let text = text.trim_start_matches('\u{feff}');
    for asset in serde_json::from_str::<Feed>(text)?.assets {
        let trusted = asset.package_id == app_id
            && is_package_file_name(&asset.file_name)
            && asset.sha256.len() == 64
            && asset.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
            && asset.size <= MAX_PACKAGE_BYTES;
        if !trusted {
            return Err(FeedError::Entry(asset.file_name));
        }
    }
    Ok(text)
}

/// Um nome de pacote não pode sair da pasta de pacotes (o Velopack 1.2 não confere).
pub fn is_package_file_name(name: &str) -> bool {
    name.ends_with(".nupkg")
        && !name.starts_with('.')
        && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"._+-".contains(&byte))
}

/// Pasta publicada com o feed. Exige HTTPS; HTTP só para esta própria máquina (testes).
///
/// # Errors
/// Endereço ilegível, com credenciais, consulta, fragmento ou esquema inseguro.
pub fn parse_base_url(text: &str) -> Result<Url, FeedError> {
    let refuse = || FeedError::Url(text.to_owned());
    let mut url = Url::parse(text.trim()).map_err(|_| refuse())?;
    let loopback = match url.host() {
        Some(Host::Domain(domain)) => domain == "localhost",
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        None => return Err(refuse()),
    };
    let secure = url.scheme() == "https" || (url.scheme() == "http" && loopback);
    let plain = url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none();
    if !secure || !plain {
        return Err(refuse());
    }
    if !url.path().ends_with('/') {
        let path = format!("{}/", url.path());
        url.set_path(&path);
    }
    Ok(url)
}

#[cfg(test)]
mod tests;
