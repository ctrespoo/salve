//! Update feed trust policy.
//!
//! Velopack verifies package SHA-256 digests against the feed. Authenticity depends on verifying the feed
//! signature. The signed comment (`app=<id> channel=<channel>`) binds the feed to its application and
//! channel.

use minisign_verify::{PublicKey, Signature};
use serde::Deserialize;
use thiserror::Error;
use url::{Host, Url};

/// Maximum size of `releases.<channel>.json`.
pub const MAX_FEED_BYTES: u64 = 4 * 1024 * 1024;
/// Maximum package size accepted from the feed.
pub const MAX_PACKAGE_BYTES: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum FeedError {
    #[error("invalid update URL: {0}")]
    Url(String),
    #[error("invalid public key: {0}")]
    PublicKey(minisign_verify::Error),
    #[error("invalid feed signature: {0}")]
    Signature(minisign_verify::Error),
    #[error("feed signed for '{found}', expected '{expected}'")]
    Audience { found: String, expected: String },
    #[error("unreadable feed: {0}")]
    Json(#[from] serde_json::Error),
    #[error("rejected feed entry: '{0}'")]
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

/// Signed comment that binds the feed to its application and channel.
pub fn trusted_comment(app_id: &str, channel: &str) -> String {
    format!("app={app_id} channel={channel}")
}

/// Verify the signature, target and entries. Return verified JSON without the BOM.
///
/// # Errors
/// Any mismatch rejects the entire feed.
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

    let text = std::str::from_utf8(feed).map_err(|_| FeedError::Entry("invalid UTF-8 text".to_owned()))?;
    let text = text.trim_start_matches('\u{feff}');
    for asset in serde_json::from_str::<Feed>(text)?.assets {
        let trusted = asset.package_id == app_id
            && is_package_file_name(&asset.file_name)
            && asset.sha256.len() == 64
            && asset.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
            && (1..=MAX_PACKAGE_BYTES).contains(&asset.size);
        if !trusted {
            return Err(FeedError::Entry(asset.file_name));
        }
    }
    Ok(text)
}

/// Keep package names inside the package directory. Velopack 1.2 does not check this.
pub fn is_package_file_name(name: &str) -> bool {
    name.ends_with(".nupkg")
        && !name.starts_with('.')
        && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"._+-".contains(&byte))
}

/// Published feed directory. Require HTTPS except for local HTTP tests.
///
/// # Errors
/// Reject malformed URLs, credentials, queries, fragments and unsafe schemes.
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
