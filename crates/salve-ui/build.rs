use std::{env, fs, io, path::PathBuf};

fn main() -> io::Result<()> {
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    let mut files = vec![];
    // Rasterização pré-filtrada para o tamanho efetivo do logo. Evita reduzir o PNG
    // de impressão em uma única amostra da textura durante o desenho.
    for (name, width, height) in [("logo-escuro", 132, 39), ("logo-claro", 132, 39), ("simbolo", 44, 44)] {
        let svg = fs::read(format!("../../design/marca/{name}.svg"))?;
        let tree = resvg::usvg::Tree::from_data(&svg, &Default::default()).map_err(io::Error::other)?;
        for scale in [1, 2] {
            let (w, h) = (width * scale, height * scale);
            let mut source =
                resvg::tiny_skia::Pixmap::new(4 * w, 4 * h).ok_or_else(|| io::Error::other(name))?;
            let mut dest = resvg::tiny_skia::Pixmap::new(w, h).ok_or_else(|| io::Error::other(name))?;
            let transform = resvg::tiny_skia::Transform::from_scale(
                4. * w as f32 / tree.size().width(),
                4. * h as f32 / tree.size().height(),
            );
            resvg::render(&tree, transform, &mut source.as_mut());
            for y in 0..h {
                for x in 0..w {
                    for ch in 0..4 {
                        let mut sum = 0u16;
                        for dy in 0..4 {
                            for dx in 0..4 {
                                let pos = (((4 * y + dy) * 4 * w + 4 * x + dx) * 4 + ch) as usize;
                                sum += u16::from(source.data()[pos]);
                            }
                        }
                        dest.data_mut()[((y * w + x) * 4 + ch) as usize] = ((sum + 8) / 16) as u8;
                    }
                }
            }
            let key = if scale == 1 { format!("{name}.png") } else { format!("{name}@2x.png") };
            let path = out.join(&key);
            dest.save_png(&path).map_err(io::Error::other)?;
            files.push(format!("({:?}, include_bytes!({:?}))", format!("marca/{key}"), path));
        }
    }
    for folder in ["icones", "fontes", "marca", "arte", "sons"] {
        let dir = format!("../../design/{folder}");
        println!("cargo:rerun-if-changed={dir}");
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if !(matches!(folder, "icones" | "fontes")
                || name.ends_with(".wav")
                || matches!(name.as_str(), "lajes.png" | "cloud-off.svg" | "messages-square.svg"))
            {
                continue;
            }
            files.push(format!(
                "({:?}, include_bytes!({:?}))",
                format!("{folder}/{name}"),
                path.canonicalize()?
            ));
        }
    }
    files.sort();
    fs::write(out.join("embedded.rs"), format!("&[{}]", files.join(",\n")))
}
