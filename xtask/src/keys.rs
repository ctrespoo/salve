use crate::args::Args;
use anyhow::{Context, Result, bail};
use minisign::{KeyAlgorithm, KeyPair, PublicKey, SecretKey, SecretKeyBox};
use salve_update::feed;
use std::{fs, io::Write, path::Path};

const PASSWORD_VARIABLE: &str = "SALVE_UPDATE_KEY_PASSWORD";

fn password() -> Option<String> {
    std::env::var(PASSWORD_VARIABLE).ok().filter(|value| !value.is_empty())
}

pub(crate) fn keygen(mut args: Args) -> Result<()> {
    let dir = args.required("dir")?;
    args.finish()?;
    generate(Path::new(&dir), password())
}

fn generate(dir: &Path, password: Option<String>) -> Result<()> {
    fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    let secret_path = dir.join("update.key");
    let public_path = dir.join("update.pub");
    if public_path.try_exists()? || secret_path.try_exists()? {
        bail!("key files already exist in {}", dir.display());
    }
    let encrypted = password.is_some();
    let pair = match password {
        Some(password) => KeyPair::generate_encrypted_keypair(KeyAlgorithm::Ed25519, Some(password)),
        None => KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519),
    }?;
    let secret = pair.sk.to_box(None)?.to_string();
    // Installed clients only trust the original key. Never replace it.
    fs::File::create_new(&secret_path)
        .and_then(|mut file| file.write_all(secret.as_bytes()))
        .with_context(|| format!("create {} (will not overwrite)", secret_path.display()))?;
    fs::File::create_new(&public_path)
        .and_then(|mut file| file.write_all(pair.pk.to_base64().as_bytes()))
        .with_context(|| format!("write {}", public_path.display()))?;
    println!("private key file: {}", secret_path.display());
    println!("public key file: {} ({})", public_path.display(), pair.pk.to_base64());
    if !encrypted {
        println!("Warning: the key has no password. Store it outside the repository and back it up.");
    }
    Ok(())
}

fn load_secret(path: &str, password: Option<String>) -> Result<SecretKey> {
    let text = fs::read_to_string(path).with_context(|| format!("read {path}"))?;
    if let Ok(secret) = SecretKeyBox::from(text.clone()).into_unencrypted_secret_key() {
        return Ok(secret);
    }
    let password = password
        .with_context(|| format!("cannot open {path}. For an encrypted key set {PASSWORD_VARIABLE}"))?;
    SecretKeyBox::from(text)
        .into_secret_key(Some(password))
        .with_context(|| format!("could not open {path} with this password"))
}

/// Accept the base64 string directly or read the last nonempty line from a file.
fn public_key(value: &str) -> Result<String> {
    let text = if Path::new(value).is_file() {
        fs::read_to_string(value).with_context(|| format!("read {value}"))?
    } else {
        value.to_owned()
    };
    text.lines().map(str::trim).rfind(|line| !line.is_empty()).map(str::to_owned).context("empty public key")
}

fn matching_public_key(secret: &SecretKey, expected: Option<&str>) -> Result<String> {
    let public = PublicKey::from_secret_key(secret)?.to_base64();
    if let Some(expected) = expected
        && public_key(expected)? != public
    {
        bail!("the signing key does not match the public key bundled in the app");
    }
    Ok(public)
}

/// Verify credentials before starting the release build, without signing anything.
pub(crate) fn check_key(mut args: Args) -> Result<()> {
    let key = args.required("key")?;
    let expected = args.required("pubkey")?;
    args.finish()?;
    let secret = load_secret(&key, password())?;
    matching_public_key(&secret, Some(&expected))?;
    println!("signing keys match");
    Ok(())
}

pub(crate) fn sign(mut args: Args) -> Result<()> {
    let key = args.required("key")?;
    let feed_path = args.required("feed")?;
    let app = args.required("app")?;
    let expected = args.optional("pubkey");
    args.finish()?;

    let secret = load_secret(&key, password())?;
    let public = matching_public_key(&secret, expected.as_deref())?;
    let bytes = fs::read(&feed_path).with_context(|| format!("read {feed_path}"))?;
    let signature = signature_for(&secret, &bytes, &app)?;
    feed::verify_feed(&bytes, &signature, &public, &app)
        .with_context(|| format!("the application would reject {feed_path}"))?;
    let signature_path = format!("{feed_path}.minisig");
    fs::write(&signature_path, signature).with_context(|| format!("write {signature_path}"))?;
    println!("signed: {signature_path}");
    Ok(())
}

fn signature_for(secret: &SecretKey, bytes: &[u8], app: &str) -> Result<String> {
    let comment = feed::trusted_comment(app);
    Ok(minisign::sign(None, secret, bytes, Some(&comment), None)?.into_string())
}

pub(crate) fn verify(mut args: Args) -> Result<()> {
    let feed_path = args.required("feed")?;
    let public = public_key(&args.required("pubkey")?)?;
    let app = args.required("app")?;
    args.finish()?;

    let bytes = fs::read(&feed_path).with_context(|| format!("read {feed_path}"))?;
    let signature_path = format!("{feed_path}.minisig");
    let signature = fs::read_to_string(&signature_path).with_context(|| format!("read {signature_path}"))?;
    let release = feed::verify_feed(&bytes, &signature, &public, &app)?;
    let package = Path::new(&feed_path).with_file_name(&release.file);
    let file = fs::File::open(&package)
        .with_context(|| format!("read {}, the package must be next to the feed", package.display()))?;
    let size = file.metadata()?.len();
    if size != release.size || !salve_package::sha256(file)?.eq_ignore_ascii_case(&release.sha256) {
        bail!("{} does not match the signed feed", package.display());
    }
    println!("verified: {}", package.display());
    println!("verified: {feed_path}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(password: Option<String>) -> Result<()> {
        let dir =
            std::env::temp_dir().join(format!("salve-keys-{}-{}", std::process::id(), password.is_some()));
        generate(&dir, password.clone())?;
        assert!(generate(&dir, None).is_err(), "existing keys must be preserved");
        let key = dir.join("update.key");
        if password.is_some() {
            assert!(load_secret(&key.to_string_lossy(), None).is_err(), "opened without a password");
            assert!(load_secret(&key.to_string_lossy(), Some("incorrect".to_owned())).is_err());
        }
        let secret = load_secret(&key.to_string_lossy(), password)?;
        let public = public_key(&dir.join("update.pub").to_string_lossy())?;
        assert_eq!(matching_public_key(&secret, Some(&public))?, public);
        assert!(matching_public_key(&secret, Some("invalid")).is_err());
        let digest = "ab".repeat(32);
        let feed = format!(r#"{{"version":"1.0.0","file":"a.tar.zst","size":1,"sha256":"{digest}"}}"#);
        let signature = signature_for(&secret, feed.as_bytes(), "SalveE2E")?;
        assert!(feed::verify_feed(feed.as_bytes(), &signature, &public, "SalveE2E").is_ok());
        let altered = format!("{feed} ");
        assert!(feed::verify_feed(altered.as_bytes(), &signature, &public, "SalveE2E").is_err());
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn verify_requires_the_signed_package() -> Result<()> {
        let dir = tempfile::tempdir()?;
        generate(dir.path(), None)?;
        let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        let digest = salve_package::sha256(&b"hello"[..])?;
        let feed = format!(r#"{{"version":"1.0.0","file":"a.tar.zst","size":5,"sha256":"{digest}"}}"#);
        fs::write(path("update.win.json"), &feed)?;
        let secret = load_secret(&path("update.key"), None)?;
        fs::write(path("update.win.json.minisig"), signature_for(&secret, feed.as_bytes(), "SalveE2E")?)?;
        let run = || -> Result<()> {
            let (feed, public) = (path("update.win.json"), path("update.pub"));
            let args = ["--feed", &feed, "--pubkey", &public, "--app", "SalveE2E"].map(str::to_owned);
            verify(Args::parse(args.into_iter())?)
        };
        assert!(run().is_err(), "a missing package looked verified");
        fs::write(path("a.tar.zst"), "hello")?;
        run()
    }

    #[test]
    fn signs_what_the_application_accepts() -> Result<()> {
        round_trip(None)
    }

    #[test]
    fn password_protects_the_key() -> Result<()> {
        round_trip(Some("test password".to_owned()))
    }
}
