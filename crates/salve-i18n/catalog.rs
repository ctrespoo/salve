use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    fs,
    path::Path,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
    name: String,
    clock: String,
    date: String,
    #[serde(default)]
    verification: BTreeMap<char, String>,
    messages: BTreeMap<String, String>,
}

fn placeholders(mut text: &str) -> Result<Vec<&str>> {
    let mut result = Vec::new();
    while let Some((before, rest)) = text.split_once('{') {
        ensure!(!before.contains('}'), "unexpected closing brace");
        let (key, after) = rest.split_once('}').context("unclosed placeholder")?;
        ensure!(!key.contains('{'), "nested placeholder");
        result.push(key);
        text = after;
    }
    ensure!(!text.contains('}'), "unexpected closing brace");
    result.sort_unstable();
    Ok(result)
}

fn validate(catalog: &Catalog, base: &Catalog, required: bool) -> Result<()> {
    ensure!(!catalog.name.trim().is_empty(), "missing language name");
    ensure!(matches!(catalog.clock.as_str(), "12h" | "24h"), "invalid clock");
    ensure!(matches!(catalog.date.as_str(), "dmy" | "mdy" | "ymd"), "invalid date");
    ensure!(!catalog.messages.is_empty(), "no messages translated");
    if let Some(mention) = catalog.messages.get("mention_room") {
        ensure!(matches!(mention.as_str(), "@room" | "@sala"), "mention_room must be @room or @sala");
    }
    if !catalog.verification.is_empty() {
        ensure!(catalog.verification.keys().eq(base.verification.keys()), "verification symbols differ");
        let mut seen = BTreeSet::new();
        for label in catalog.verification.values() {
            ensure!(
                !label.trim().is_empty() && seen.insert(label.trim()),
                "blank or duplicate verification label {label:?}"
            );
        }
    }
    for (key, original) in &base.messages {
        ensure!(
            key.starts_with(|c: char| c.is_ascii_lowercase())
                && key.bytes().all(|b| b.is_ascii_lowercase() || b == b'_' || b.is_ascii_digit()),
            "invalid message key {key}"
        );
        let Some(text) = catalog.messages.get(key) else {
            ensure!(!required, "missing key {key}");
            continue;
        };
        ensure!(!text.trim().is_empty(), "empty message {key}");
        ensure!(
            placeholders(original)?
                == placeholders(text).with_context(|| format!("invalid placeholder in {key}"))?,
            "placeholders differ for {key}"
        );
    }
    for key in catalog.messages.keys() {
        ensure!(base.messages.contains_key(key), "unknown key {key}");
    }
    Ok(())
}

pub fn generate(dir: &Path) -> Result<String> {
    let mut catalogs = BTreeMap::new();
    for file in fs::read_dir(dir)? {
        let path = file?.path();
        if !path.extension().is_some_and(|ext| ext == "toml") {
            continue;
        }
        let tag = path.file_stem().and_then(|s| s.to_str()).context("invalid locale filename")?;
        ensure!(
            tag.split('-').all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric())),
            "invalid locale tag {tag}"
        );
        let contents = fs::read_to_string(&path)?;
        let catalog: Catalog = toml::from_str(&contents).with_context(|| format!("invalid catalog {tag}"))?;
        ensure!(
            catalogs.insert(tag.to_ascii_lowercase(), (tag.to_owned(), catalog)).is_none(),
            "duplicate locale {tag}"
        );
    }
    let (_, base) = catalogs.get("en").context("missing en.toml")?;
    ensure!(base.verification.len() == 64, "expected 64 Matrix SAS symbols");
    let mut code = String::from("/// All user-facing strings in one locale.\npub struct Texts {\n");
    let mut locales = String::new();
    let mut ids = String::new();
    for key in base.messages.keys() {
        writeln!(code, "pub {key}: &'static str,")?;
    }
    code.push_str("}\nimpl Language {\n");
    ensure!(
        catalogs.get("pt-br").is_some_and(|(tag, _)| tag == "pt-BR")
            && catalogs.get("en").is_some_and(|(tag, _)| tag == "en"),
        "missing pt-BR.toml"
    );
    for (i, (tag, catalog)) in catalogs.values().enumerate() {
        let built_in = matches!(tag.as_str(), "pt-BR" | "en");
        validate(catalog, base, built_in).with_context(|| format!("{tag}.toml"))?;
        let translated = catalog.messages.len();
        let name = &catalog.name;
        let date = match catalog.date.as_str() {
            "dmy" => "DayFirst",
            "mdy" => "MonthFirst",
            _ => "YearFirst",
        };
        let twelve = catalog.clock == "12h";
        if built_in {
            let id = tag.replace('-', "_").to_ascii_uppercase();
            writeln!(code, "/// Built-in language.\npub const {id}: Self = Self({i});")?;
        }
        write!(ids, "Self({i}),")?;
        writeln!(
            locales,
            "Locale{{tag:{tag:?}, name:{name:?}, translated:{translated}, twelve_hour:{twelve}, date:DateOrder::{date}, verification:&["
        )?;
        for (symbol, label) in &catalog.verification {
            writeln!(locales, "({symbol:?},{label:?}),")?;
        }
        locales.push_str("], texts:Texts{\n");
        // Resolve fallbacks here so rendering still uses direct typed fields.
        for (key, original) in &base.messages {
            let text = catalog.messages.get(key).unwrap_or(original);
            writeln!(locales, "{key}:{text:?},")?;
        }
        locales.push_str("}},\n");
    }
    writeln!(code, "/// Languages available in the picker.\npub const ALL: &'static [Self] = &[{ids}];\n}}")?;
    writeln!(code, "const MESSAGE_COUNT: usize = {};", base.messages.len())?;
    writeln!(code, "static LOCALES: &[Locale] = &[{locales}];")?;
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verification_captions_and_room_mentions_are_checked() {
        let base: Catalog = toml::from_str(include_str!("locales/en.toml")).unwrap();
        let mut other: Catalog = toml::from_str(include_str!("locales/pt-BR.toml")).unwrap();
        other.verification.insert('🐶', "Gato".into());
        assert!(validate(&other, &base, true).is_err());
        other.verification.remove(&'🐶');
        assert!(validate(&other, &base, true).is_err());
        other.verification.clear();
        validate(&other, &base, true).unwrap();
        other.messages.insert("mention_room".into(), "@everyone".into());
        assert!(validate(&other, &base, true).is_err());
    }

    #[test]
    fn placeholders_can_move_but_must_keep_names_and_counts() {
        assert_eq!(placeholders("{} {name} {}").unwrap(), placeholders("{name} {} {}").unwrap());
        for text in ["{", "}", "}{", "{{x}}"] {
            assert!(placeholders(text).is_err());
        }
        let base: Catalog = toml::from_str(include_str!("locales/en.toml")).unwrap();
        let mut other: Catalog = toml::from_str(include_str!("locales/pt-BR.toml")).unwrap();
        validate(&other, &base, true).unwrap();
        for wrong in ["", "{}", "{other} {}", "{} {name} {}"] {
            other.messages.insert("created_named".into(), wrong.into());
            assert!(validate(&other, &base, true).is_err());
        }
        other.messages.remove("created_named");
        assert!(validate(&other, &base, true).is_err());
    }
}
