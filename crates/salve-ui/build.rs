use std::{env, fs, io, path::PathBuf};

fn main() -> io::Result<()> {
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    let mut files = vec![];
    // Prefilter the print-resolution logo at its display size so the renderer does not have to downscale it
    // in one texture sample.
    for (name, width, height) in [("logo-dark", 132, 39), ("logo-light", 132, 39), ("symbol", 44, 44)] {
        let svg = fs::read(format!("../../design/brand/{name}.svg"))?;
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
            files.push(format!("({:?}, include_bytes!({:?}))", format!("brand/{key}"), path));
        }
    }
    // Render the profile art and chat patterns once. Settings uses small
    // swatches so browsing the options never uploads four full textures.
    const PATTERNS: [&str; 4] = ["quintal", "orla", "folhagem", "arraial"];
    for name in ["mar", "mata", "festa", "terraco"].into_iter().chain(PATTERNS) {
        let svg = fs::read(format!("../../design/art/{name}.svg"))?;
        let tree = resvg::usvg::Tree::from_data(&svg, &Default::default()).map_err(io::Error::other)?;
        let size = tree.size().to_int_size();
        let mut art = resvg::tiny_skia::Pixmap::new(size.width(), size.height())
            .ok_or_else(|| io::Error::other(name))?;
        resvg::render(&tree, resvg::tiny_skia::Transform::identity(), &mut art.as_mut());
        let path = out.join(format!("{name}.png"));
        art.save_png(&path).map_err(io::Error::other)?;
        files.push(format!("({:?}, include_bytes!({:?}))", format!("art/{name}.png"), path));
        if PATTERNS.contains(&name) {
            let mut preview =
                resvg::tiny_skia::Pixmap::new(256, 136).ok_or_else(|| io::Error::other(name))?;
            resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(0.5, 0.5), &mut preview.as_mut());
            let path = out.join(format!("{name}-swatch.png"));
            preview.save_png(&path).map_err(io::Error::other)?;
            files.push(format!("({:?}, include_bytes!({:?}))", format!("art/{name}-swatch.png"), path));
        }
    }
    println!("cargo:rerun-if-changed=../../design/stickers");
    for name in ["love", "laugh", "cool", "coffee", "surprise", "party", "sleep", "hug"] {
        let tree = resvg::usvg::Tree::from_data(
            &fs::read(format!("../../design/stickers/{name}.svg"))?,
            &Default::default(),
        )
        .map_err(io::Error::other)?;
        for (size, folder) in [(96, "small"), (192, "dense"), (384, "full")] {
            let mut art = resvg::tiny_skia::Pixmap::new(size, size).ok_or_else(|| io::Error::other(name))?;
            let scale = size as f32 / tree.size().width();
            resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut art.as_mut());
            let path = out.join(format!("sticker-{name}-{size}.png"));
            art.save_png(&path).map_err(io::Error::other)?;
            files.push(format!(
                "({:?}, include_bytes!({:?}))",
                format!("{folder}/stickers/{name}.png"),
                path
            ));
        }
    }
    for folder in ["icons", "fonts", "brand", "art"] {
        let dir = format!("../../design/{folder}");
        println!("cargo:rerun-if-changed={dir}");
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if !(matches!(folder, "icons" | "fonts")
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
