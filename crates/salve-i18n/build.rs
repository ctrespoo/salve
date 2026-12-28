mod catalog;
use std::{
    env, fs,
    path::{Path, PathBuf},
};

fn main() -> anyhow::Result<()> {
    println!("cargo:rerun-if-changed=locales");
    let code = catalog::generate(Path::new("locales"))?;
    let out = PathBuf::from(env::var("OUT_DIR")?);
    fs::write(out.join("catalog.rs"), code)?;
    Ok(())
}
