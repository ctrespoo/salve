use crate::args::Args;
use anyhow::{Context, Result, bail};
use semver::Version;
use serde::Deserialize;
use std::{fs, path::Path};

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Feed {
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Asset {
    version: String,
}

pub(crate) fn check_version(mut args: Args) -> Result<()> {
    let version = args.required("version")?;
    let feed = args.optional("feed");
    args.finish()?;

    let text = match &feed {
        Some(path) if Path::new(path).exists() => {
            Some(fs::read_to_string(path).with_context(|| format!("read {path}"))?)
        }
        Some(_) | None => None,
    };
    check(&version, text.as_deref())?;
    println!("version {version} can be published");
    Ok(())
}

/// Velopack compares plain semantic versions. Pre-releases and build metadata are not stable releases.
fn check(version: &str, feed: Option<&str>) -> Result<()> {
    let parsed = Version::parse(version).with_context(|| format!("invalid version: {version}"))?;
    if !parsed.pre.is_empty() || !parsed.build.is_empty() {
        bail!("use only digits in {version} (x.y.z)");
    }
    let Some(feed) = feed else { return Ok(()) };
    let feed: Feed = serde_json::from_str(feed.trim_start_matches('\u{feff}')).context("invalid feed")?;
    for asset in feed.assets {
        let published = Version::parse(&asset.version)
            .with_context(|| format!("invalid version in feed: {}", asset.version))?;
        if parsed <= published {
            bail!("version {version} must be newer than {published}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_must_grow() {
        let feed = "\u{feff}{\"Assets\":[{\"Version\":\"1.2.0\"},{\"Version\":\"1.10.0\"}]}";
        assert!(check("1.10.1", Some(feed)).is_ok());
        assert!(check("1.10.0", Some(feed)).is_err());
        assert!(check("1.9.0", Some(feed)).is_err());
        assert!(check("0.1.0", None).is_ok());
        for invalid in ["1.0", "01.0.0", "1.0.0-beta", "1.0.0+a", "v1.0.0"] {
            assert!(check(invalid, None).is_err(), "{invalid}");
        }
    }
}
