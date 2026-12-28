use super::*;
use minisign::{KeyAlgorithm, KeyPair};

const FEED: &str = r#"{"version":"1.0.0","file":"SalveE2E-1.0.0-win-x64.tar.zst","size":10,"sha256":"ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01"}"#;

struct Signed {
    key: String,
    signature: String,
}

impl Signed {
    fn new(feed: &str) -> Self {
        let pair = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).unwrap();
        let comment = trusted_comment("SalveE2E");
        let signature = minisign::sign(None, &pair.sk, feed.as_bytes(), Some(&comment), None).unwrap();
        Self { key: pair.pk.to_base64(), signature: signature.into_string() }
    }

    fn verify(&self, feed: &str, app: &str) -> Result<Release, FeedError> {
        verify_feed(feed.as_bytes(), &self.signature, &self.key, app)
    }
}

#[test]
fn accepts_only_the_signed_feed_of_this_app() {
    let signed = Signed::new(FEED);
    let release = signed.verify(FEED, "SalveE2E").unwrap();
    assert_eq!((release.version, release.size), (Version::new(1, 0, 0), 10));
    let tampered = FEED.replace("\"size\":10", "\"size\":11");
    assert!(matches!(signed.verify(&tampered, "SalveE2E"), Err(FeedError::Signature(_))));
    assert!(matches!(signed.verify(FEED, "Salve"), Err(FeedError::Audience { .. })));
    let other_key = Signed { key: Signed::new(FEED).key, ..Signed::new(FEED) };
    assert!(matches!(other_key.verify(FEED, "SalveE2E"), Err(FeedError::Signature(_))));
    let garbage = Signed { signature: "invalid".to_owned(), ..signed };
    assert!(matches!(garbage.verify(FEED, "SalveE2E"), Err(FeedError::Signature(_))));
}

#[test]
fn a_signed_feed_still_cannot_leave_the_packages_folder() {
    for feed in [
        FEED.replace("SalveE2E-1.0.0", "..\\\\mal-1.0.0"),
        FEED.replace("\"1.0.0\"", "\"1.0.0-beta\""),
        FEED.replace("ab01ab01", ""),
        FEED.replace("\"size\":10", "\"size\":0"),
    ] {
        let result = Signed::new(&feed).verify(&feed, "SalveE2E");
        assert!(matches!(result, Err(FeedError::Release(..))), "{feed}");
    }
}

#[test]
fn package_names() {
    assert!(is_package_file_name("Salve-1.2.3-win-x64.tar.zst"));
    for name in ["..\\x.tar.zst", "../x.tar.zst", "c:x.tar.zst", ".x.tar.zst", "x.exe", "a b.tar.zst", ""] {
        assert!(!is_package_file_name(name), "{name}");
    }
}

#[test]
fn base_url_requires_https_outside_this_machine() {
    let ok = |text: &str| parse_base_url(text).map(String::from).ok();
    assert_eq!(ok("https://salve.example/releases").as_deref(), Some("https://salve.example/releases/"));
    assert_eq!(ok("http://127.0.0.1:8080/r/").as_deref(), Some("http://127.0.0.1:8080/r/"));
    assert!(ok("http://localhost/r").is_some());
    assert!(ok("http://[::1]/r").is_some());
    for text in [
        "http://salve.example/r",
        "file:///c:/r",
        "https://user:pw@salve.example/r",
        "https://salve.example/r?x=1",
        "salve.example/r",
        "",
    ] {
        assert_eq!(ok(text), None, "{text}");
    }
}
