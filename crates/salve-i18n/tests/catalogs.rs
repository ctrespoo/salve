#[path = "../catalog.rs"]
mod catalog;

#[test]
fn catalogs_are_valid() {
    catalog::generate(std::path::Path::new("locales")).unwrap();
}

#[test]
fn adding_a_catalog_registers_it_without_rust_edits() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    for tag in ["en", "pt-BR"] {
        let name = format!("{tag}.toml");
        fs::copy(std::path::Path::new("locales").join(&name), dir.path().join(&name)).unwrap();
    }
    let fixture = format!(
        "name = \"Temporary language\"\nclock = \"24h\"\ndate = \"ymd\"\n[messages]{}",
        include_str!("../locales/en.toml").split_once("[messages]").unwrap().1
    );
    fs::write(dir.path().join("zz-Test.toml"), &fixture).unwrap();
    let code = catalog::generate(dir.path()).unwrap();
    assert!(code.contains("zz-Test"));
    assert!(code.contains("Temporary language"));
    assert!(code.contains("Self(2),"));
    let partial = r#"name = "Community translation"
clock = "24h"
date = "dmy"
[messages]
cancel = "Test cancellation"
"#;
    let path = dir.path().join("zz-Test.toml");
    fs::write(&path, partial).unwrap();
    let code = catalog::generate(dir.path()).unwrap();
    let locale = code.split_once("Community translation").unwrap().1;
    assert!(locale.contains("translated:1,"));
    assert!(locale.contains("cancel:\"Test cancellation\""));
    assert!(locale.contains("send:\"Send\""));
    for invalid in ["send = \"\"", "send = \"{} arrow\"", "typo_key = \"old\""] {
        fs::write(&path, format!("{partial}{invalid}")).unwrap();
        assert!(catalog::generate(dir.path()).is_err());
    }
    fs::write(&path, partial).unwrap();
    fs::write(dir.path().join("zz-!.toml"), &fixture).unwrap();
    assert!(catalog::generate(dir.path()).is_err());
}
