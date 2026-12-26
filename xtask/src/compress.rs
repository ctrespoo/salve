use crate::args::Args;
use anyhow::{Context, Result};
use flate2::{Compression, write::GzEncoder};
use std::{fs, io::Write, path::Path};

/// Formatos que encolhem; imagens, áudio e fontes woff já são comprimidos.
const EXTENSIONS: &[&str] = &["css", "html", "js", "json", "map", "mjs", "svg", "ttf", "txt", "wasm", "xml"];

pub(crate) fn run(mut args: Args) -> Result<()> {
    let dir = args.positional("a pasta a comprimir")?;
    args.finish()?;
    let count = directory(Path::new(&dir))?;
    println!("{count} arquivos comprimidos em {dir}");
    Ok(())
}

fn directory(dir: &Path) -> Result<usize> {
    let mut count = 0;
    for entry in fs::read_dir(dir).with_context(|| format!("ler {}", dir.display()))? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            count += directory(&path)?;
            continue;
        }
        let compressible = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| EXTENSIONS.iter().any(|known| extension.eq_ignore_ascii_case(known)));
        if compressible {
            file(&path).with_context(|| format!("comprimir {}", path.display()))?;
            count += 1;
        }
    }
    Ok(count)
}

fn file(path: &Path) -> Result<()> {
    let data = fs::read(path)?;

    let mut brotli = Vec::new();
    brotli::CompressorWriter::new(&mut brotli, 64 * 1024, 11, 22).write_all(&data)?;
    let mut gzip = GzEncoder::new(Vec::new(), Compression::best());
    gzip.write_all(&data)?;

    for (suffix, compressed) in [("br", brotli), ("gz", gzip.finish()?)] {
        let mut name = path.as_os_str().to_owned();
        name.push(format!(".{suffix}"));
        let target = Path::new(&name);
        // Uma versão maior que o original, ou de uma execução anterior, não pode ser servida.
        if compressed.len() < data.len() {
            fs::write(target, compressed)?;
        } else if target.exists() {
            fs::remove_file(target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn writes_copies_that_decode_to_the_original() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("salve-compress-{}", std::process::id()));
        fs::create_dir_all(dir.join("assets"))?;
        let original = "salve ".repeat(1000);
        fs::write(dir.join("assets/app.js"), &original)?;
        fs::write(dir.join("assets/foto.png"), &original)?;
        fs::write(dir.join("assets/curto.js"), "a")?;

        assert_eq!(directory(&dir)?, 2);

        let mut from_gzip = String::new();
        flate2::read::GzDecoder::new(fs::File::open(dir.join("assets/app.js.gz"))?)
            .read_to_string(&mut from_gzip)?;
        let mut from_brotli = String::new();
        brotli::Decompressor::new(fs::File::open(dir.join("assets/app.js.br"))?, 4096)
            .read_to_string(&mut from_brotli)?;
        assert_eq!(from_gzip, original);
        assert_eq!(from_brotli, original);
        assert!(!dir.join("assets/foto.png.br").exists());
        assert!(!dir.join("assets/curto.js.br").exists());
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
