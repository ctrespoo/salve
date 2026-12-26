use crate::args::Args;
use anyhow::{Context, Result, bail};
use semver::Version;
use serde::Deserialize;
use std::{
    fs,
    path::{Path, PathBuf},
};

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
            Some(fs::read_to_string(path).with_context(|| format!("ler {path}"))?)
        }
        Some(_) | None => None,
    };
    check(&version, text.as_deref())?;
    println!("versão {version} pode ser publicada");
    Ok(())
}

/// O Velopack compara SemVer; sufixos e zeros à esquerda ficam fora do Salve.
fn check(version: &str, feed: Option<&str>) -> Result<()> {
    let parsed = Version::parse(version).with_context(|| format!("versão inválida: {version}"))?;
    if !parsed.pre.is_empty() || !parsed.build.is_empty() {
        bail!("use só números em {version} (x.y.z)");
    }
    let Some(feed) = feed else { return Ok(()) };
    let feed: Feed = serde_json::from_str(feed.trim_start_matches('\u{feff}')).context("feed ilegível")?;
    for asset in feed.assets {
        let published = Version::parse(&asset.version)
            .with_context(|| format!("versão inválida no feed: {}", asset.version))?;
        if parsed <= published {
            bail!("a versão {version} não é maior que a publicada ({published})");
        }
    }
    Ok(())
}

pub(crate) fn prune(mut args: Args) -> Result<()> {
    let releases = PathBuf::from(args.positional("a pasta de releases")?);
    let out = args.optional("out").map(PathBuf::from);
    let channel = args.optional("channel").unwrap_or_else(|| "win".to_owned());
    let keep = match args.optional("keep-deltas") {
        Some(text) => text.parse().with_context(|| format!("--keep-deltas inválido: {text}"))?,
        None => 10,
    };
    args.finish()?;

    let names = file_names(&releases)?;
    let kept = keep_packages(&names, keep)?;
    match out {
        Some(out) => publish(&releases, &out, &names, &kept, &channel),
        None => {
            for name in names.iter().filter(|name| name.ends_with(".nupkg") && !kept.contains(name)) {
                fs::remove_file(releases.join(name)).with_context(|| format!("apagar {name}"))?;
                println!("apagado: {name}");
            }
            Ok(())
        }
    }
}

fn file_names(dir: &Path) -> Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(dir).with_context(|| format!("ler {}", dir.display()))? {
        let entry = entry?;
        if entry.file_type()?.is_file()
            && let Ok(name) = entry.file_name().into_string()
        {
            names.push(name);
        }
    }
    Ok(names)
}

/// `<id>-<versão>-full.nupkg` ou `-delta`. O id pode ter hífen.
fn package(name: &str) -> Option<(Version, bool)> {
    let stem = name.strip_suffix(".nupkg")?;
    let (stem, delta) = match stem.strip_suffix("-delta") {
        Some(stem) => (stem, true),
        None => (stem.strip_suffix("-full")?, false),
    };
    let version = Version::parse(stem.rsplit_once('-')?.1).ok()?;
    Some((version, delta))
}

/// Último completo e os `keep` deltas mais novos.
fn keep_packages(names: &[String], keep: usize) -> Result<Vec<String>> {
    let (mut fulls, mut deltas) = (Vec::new(), Vec::new());
    for name in names.iter().filter(|name| name.ends_with(".nupkg")) {
        let (version, delta) =
            package(name).with_context(|| format!("nome de pacote desconhecido: {name}"))?;
        if delta { &mut deltas } else { &mut fulls }.push((version, name));
    }
    fulls.sort_unstable();
    deltas.sort_unstable();
    let latest = fulls.pop().context("nenhum pacote completo na pasta")?;
    let mut kept = vec![latest.1.clone()];
    kept.extend(deltas.into_iter().rev().take(keep).map(|(_, name)| name.clone()));
    Ok(kept)
}

/// Deixa em `out` só o que o servidor entrega em `/releases/`.
fn publish(releases: &Path, out: &Path, names: &[String], kept: &[String], channel: &str) -> Result<()> {
    let feed = format!("releases.{channel}.json");
    let signature = format!("{feed}.minisig");
    let installer = format!("-{channel}-Setup.exe");
    for required in [&feed, &signature] {
        if !names.contains(required) {
            bail!("falta {required} em {}", releases.display());
        }
    }
    if !names.iter().any(|name| name.ends_with(&installer)) {
        bail!("falta o instalador (*{installer}) em {}", releases.display());
    }

    fs::create_dir_all(out).with_context(|| format!("criar {}", out.display()))?;
    if fs::canonicalize(out)? == fs::canonicalize(releases)? {
        bail!("--out não pode ser a própria pasta de releases");
    }
    // Só apaga o que uma publicação anterior teria copiado.
    for name in file_names(out)? {
        if name.ends_with(".nupkg") || name.ends_with(&installer) || name.starts_with(&feed) {
            fs::remove_file(out.join(&name)).with_context(|| format!("apagar {name}"))?;
        }
    }
    let publishable = names.iter().filter(|name| {
        **name == feed || **name == signature || name.ends_with(&installer) || kept.contains(name)
    });
    for name in publishable {
        fs::copy(releases.join(name), out.join(name)).with_context(|| format!("copiar {name}"))?;
        println!("publicado: {name}");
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

    #[test]
    fn keeps_latest_full_and_newest_deltas() -> Result<()> {
        let mut names = Vec::new();
        for minor in 1..=12 {
            names.push(format!("Salve-1.{minor}.0-full.nupkg"));
            names.push(format!("Salve-1.{minor}.0-delta.nupkg"));
        }
        let kept = keep_packages(&names, 10)?;
        assert_eq!(kept.len(), 11);
        assert_eq!(kept[0], "Salve-1.12.0-full.nupkg");
        assert!(kept.contains(&"Salve-1.3.0-delta.nupkg".to_owned()));
        assert!(!kept.contains(&"Salve-1.2.0-delta.nupkg".to_owned()));
        assert!(keep_packages(&["estranho.nupkg".to_owned()], 10).is_err());
        Ok(())
    }
}
