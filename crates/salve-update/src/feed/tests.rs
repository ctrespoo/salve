use super::*;
use minisign::{KeyAlgorithm, KeyPair};

const FEED: &str = r#"{"Assets":[{"PackageId":"SalveE2E","FileName":"SalveE2E-1.0.0-full.nupkg","SHA256":"ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01","Size":10}]}"#;

struct Signed {
    key: String,
    signature: String,
}

impl Signed {
    fn new(feed: &str) -> Self {
        let pair = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).unwrap();
        let comment = trusted_comment("SalveE2E", "win");
        let signature = minisign::sign(None, &pair.sk, feed.as_bytes(), Some(&comment), None).unwrap();
        Self { key: pair.pk.to_base64(), signature: signature.into_string() }
    }

    fn verify(&self, feed: &str, app: &str, channel: &str) -> Result<(), FeedError> {
        verify_feed(feed.as_bytes(), &self.signature, &self.key, app, channel).map(|_| ())
    }
}

#[test]
fn accepts_only_the_signed_feed_of_this_app_and_channel() {
    let signed = Signed::new(FEED);
    assert!(signed.verify(FEED, "SalveE2E", "win").is_ok());
    let tampered = FEED.replace("\"Size\":10", "\"Size\":11");
    assert!(matches!(signed.verify(&tampered, "SalveE2E", "win"), Err(FeedError::Signature(_))));
    assert!(matches!(signed.verify(FEED, "Salve", "win"), Err(FeedError::Audience { .. })));
    assert!(matches!(signed.verify(FEED, "SalveE2E", "beta"), Err(FeedError::Audience { .. })));
    let other_key = Signed { key: Signed::new(FEED).key, ..Signed::new(FEED) };
    assert!(matches!(other_key.verify(FEED, "SalveE2E", "win"), Err(FeedError::Signature(_))));
    let garbage = Signed { signature: "invalid".to_owned(), ..signed };
    assert!(matches!(garbage.verify(FEED, "SalveE2E", "win"), Err(FeedError::Signature(_))));
}

#[test]
fn a_signed_feed_still_cannot_leave_the_packages_folder() {
    for feed in [
        FEED.replace("SalveE2E-1.0.0", "..\\\\mal-1.0.0"),
        FEED.replace("\"PackageId\":\"SalveE2E\"", "\"PackageId\":\"Other\""),
        FEED.replace("ab01ab01", ""),
        FEED.replace("\"Size\":10", "\"Size\":0"),
    ] {
        let result = Signed::new(&feed).verify(&feed, "SalveE2E", "win");
        assert!(matches!(result, Err(FeedError::Entry(_))), "{feed}");
    }
}

#[test]
fn package_names() {
    assert!(is_package_file_name("Salve-1.2.3-delta.nupkg"));
    for name in ["..\\x.nupkg", "../x.nupkg", "c:x.nupkg", ".x.nupkg", "x.exe", "a b.nupkg", ""] {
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
