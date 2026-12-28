//! Report coverage or print only the missing entries for a community catalog.
use anyhow::{Context, Result, ensure};
use salve_i18n::Language;
use std::{env, fs, path::Path};

fn messages(tag: &str) -> Result<toml::Table> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("locales").join(format!("{tag}.toml"));
    let data = fs::read_to_string(&path).with_context(|| path.display().to_string())?;
    let mut catalog: toml::Table = toml::from_str(&data)?;
    match catalog.remove("messages") {
        Some(toml::Value::Table(entries)) => Ok(entries),
        _ => anyhow::bail!("Missing [messages] in {}", path.display()),
    }
}

fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let Some(tag) = args.next() else {
        for language in Language::ALL {
            println!("{}\t{}%\t{}", language.tag(), language.coverage(), language.name());
        }
        return Ok(());
    };
    ensure!(args.next().is_none(), "Pass only one language tag, such as fr-CA");
    let language = Language::ALL
        .iter()
        .find(|l| l.tag().eq_ignore_ascii_case(&tag))
        .context("No matching catalog. Add a TOML file under crates/salve-i18n/locales first.")?;
    let selected = messages(language.tag())?;
    let base = messages("en")?;
    let count = base.len() - selected.len();
    println!("# {} has {count} missing messages out of {}.", language.tag(), base.len());
    if count > 0 {
        println!("# Translate the values you want to add, then paste those lines under [messages].");
        for (key, text) in base {
            if !selected.contains_key(&key) {
                println!("{key} = {text}");
            }
        }
    }
    Ok(())
}
