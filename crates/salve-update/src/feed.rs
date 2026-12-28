//! Update feed trust policy.
//!
//! The feed is a small JSON file that describes the latest release. Its signature proves authenticity and its
//! SHA-256 covers the package. The signed comment (`app=<id> channel=win`) binds the feed to its application
//! and platform.

use minisign_verify::{PublicKey, Signature};
use salve_package::is_stable;
use semver::Version;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::{Host, Url};

/// Name of the feed among the release files. Its signature adds `.minisig`.
pub const FEED_NAME: &str = "update.win.json";
/// Extension of update packages.
pub const PACKAGE_EXTENSION: &str = ".tar.zst";
/// Maximum size of the feed and of its signature.
pub const MAX_FEED_BYTES: u64 = 1024 * 1024;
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
    #[error("rejected release: {0} {1}")]
    Release(Version, String),
}

/// The latest published version.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct Release {
    pub version: Version,
    /// Package next to the feed.
    pub file: String,
    pub size: u64,
    pub sha256: String,
    /// Markdown shown before restarting. May be empty.
    #[serde(default)]
    pub notes: String,
}

/// Signed comment that binds the feed to its application.
pub fn trusted_comment(app_id: &str) -> String {
    format!("app={app_id} channel=win")
}

/// Verify the signature, target and contents of a feed.
///
/// # Errors
/// Any mismatch rejects the feed.
pub fn verify_feed(
    feed: &[u8],
    signature: &str,
    public_key: &str,
    app_id: &str,
) -> Result<Release, FeedError> {
    let key = PublicKey::from_base64(public_key.trim()).map_err(FeedError::PublicKey)?;
    let signature = Signature::decode(signature).map_err(FeedError::Signature)?;
    key.verify(feed, &signature, false).map_err(FeedError::Signature)?;

    let expected = trusted_comment(app_id);
    if signature.trusted_comment() != expected {
        return Err(FeedError::Audience { found: signature.trusted_comment().to_owned(), expected });
    }

    let release: Release = serde_json::from_slice(feed)?;
    let trusted = is_stable(&release.version)
        && is_package_file_name(&release.file)
        && release.sha256.len() == 64
        && release.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
        && (1..=MAX_PACKAGE_BYTES).contains(&release.size);
    if trusted { Ok(release) } else { Err(FeedError::Release(release.version, release.file)) }
}

/// Keep package names inside the package directory.
pub fn is_package_file_name(name: &str) -> bool {
    name.ends_with(PACKAGE_EXTENSION)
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
