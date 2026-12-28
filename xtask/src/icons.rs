//! Brand icons for the desktop, installer and Web clients.

use crate::args::Args;
use std::{fs, path::Path};
use tiny_skia::{Pixmap, Transform};

fn render(name: &str, w: u32, h: u32) -> anyhow::Result<Vec<u8>> {
    let tree = resvg::usvg::Tree::from_data(&fs::read(format!("{name}.svg"))?, &Default::default())?;
    let mut map = Pixmap::new(w, h).ok_or_else(|| anyhow::anyhow!("invalid dimensions"))?;
    resvg::render(
        &tree,
        Transform::from_scale(w as f32 / tree.size().width(), h as f32 / tree.size().height()),
        &mut map.as_mut(),
    );
    Ok(map.encode_png()?)
}

fn ico(name: &str, sizes: &[u32]) -> anyhow::Result<()> {
    let mut out = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut data = Vec::new();
    for &s in sizes {
        let bytes = render("icon", s, s)?;
        out.extend([s as u8, s as u8, 0, 0, 1, 0, 32, 0]);
        out.extend((bytes.len() as u32).to_le_bytes());
        out.extend(((6 + 16 * sizes.len() + data.len()) as u32).to_le_bytes());
        data.extend(bytes);
    }
    out.extend(data);
    fs::write(name, out)?;
    Ok(())
}

pub(crate) fn generate(args: Args) -> anyhow::Result<()> {
    args.finish()?;
    std::env::set_current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../design/brand"))?;
    for n in [16, 20, 24, 32, 40, 48, 64, 128, 180, 192, 256, 512] {
        let f = format!("icon-{n}.png");
        fs::write(&f, render("icon", n, n)?)?;
        if matches!(n, 180 | 192 | 512) {
            fs::copy(&f, format!("../../apps/web/static/icons/{f}"))?;
        }
    }
    for (name, w, h) in [
        ("icon", 1024, 1024),
        ("symbol", 512, 512),
        ("favicon", 64, 64),
        ("logo-dark", 1020, 300),
        ("logo-light", 1020, 300),
    ] {
        fs::write(format!("{name}.png"), render(name, w, h)?)?;
    }
    ico("salve.ico", &[16, 20, 24, 32, 40, 48, 64, 128, 256])?;
    ico("favicon.ico", &[16, 32, 48])?;
    fs::copy("favicon.ico", "../../apps/web/static/favicon.ico")?;
    Ok(())
}
