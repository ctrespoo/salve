#![cfg_attr(windows, windows_subsystem = "windows")]
//! Visual prototype only. No installation, network access or process launch.
use anyhow::{Context, Result};
use fontdue::Font;
use minifb::{Key, MouseButton, MouseMode, Window, WindowOptions};
use std::time::Instant;
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Transform};

const W: usize = 520;
const H: usize = 308;
const DURATION: f32 = 7.0;
const INK: u32 = 0x002f33;
const GOLD: u32 = 0xffcf06;
const PAPER: u32 = 0xfff2dc;

fn color(c: u32) -> Color {
    Color::from_rgba8((c >> 16) as u8, (c >> 8) as u8, c as u8, 255)
}
fn brush(c: u32) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(color(c));
    p
}
fn rect(p: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, c: u32) {
    if let Some(r) = Rect::from_xywh(x, y, w, h) {
        p.fill_rect(r, &brush(c), Transform::identity(), None)
    }
}
fn disk(p: &mut Pixmap, x: f32, y: f32, r: f32, c: u32) {
    if let Some(path) = PathBuilder::from_circle(x, y, r) {
        p.fill_path(&path, &brush(c), FillRule::Winding, Transform::identity(), None)
    }
}
fn sprite(p: &mut Pixmap, asset: &Pixmap, x: i32, y: i32) {
    p.draw_pixmap(x, y, asset.as_ref(), &PixmapPaint::default(), Transform::identity(), None)
}
fn scaled(bytes: &[u8], w: u32, h: u32) -> Result<Pixmap> {
    let src = Pixmap::decode_png(bytes)?;
    let mut out = Pixmap::new(w, h).context("Sprite size")?;
    let paint = PixmapPaint { quality: tiny_skia::FilterQuality::Bicubic, ..Default::default() };
    out.draw_pixmap(
        0,
        0,
        src.as_ref(),
        &paint,
        Transform::from_scale(w as f32 / src.width() as f32, h as f32 / src.height() as f32),
        None,
    );
    Ok(out)
}
fn label(p: &mut Pixmap, font: &Font, text: &str, x: i32, y: i32, size: f32, c: u32) {
    let mut cursor = x as f32;
    for ch in text.chars() {
        let (m, alpha) = font.rasterize(ch, size);
        for (i, a) in alpha.into_iter().enumerate() {
            let px = cursor.round() as i32 + m.xmin + (i % m.width) as i32;
            let py = y - m.ymin - m.height as i32 + (i / m.width) as i32;
            if !(0..W as i32).contains(&px) || !(0..H as i32).contains(&py) {
                continue;
            }
            let idx = 4 * (py as usize * W + px as usize);
            for (channel, target) in
                p.data_mut()[idx..idx + 3].iter_mut().zip([(c >> 16) as u8, (c >> 8) as u8, c as u8])
            {
                *channel = ((u16::from(target) * u16::from(a) + u16::from(*channel) * u16::from(255 - a))
                    / 255) as u8;
            }
        }
        cursor += m.advance_width;
    }
}
fn status(progress: f32, pt: bool) -> &'static str {
    let steps = if pt {
        [
            "Preparando o Salve…",
            "Instalando o aplicativo…",
            "Criando atalhos…",
            "Abrindo o Salve…",
            "Fim da prévia",
        ]
    } else {
        [
            "Getting Salve ready…",
            "Installing the app…",
            "Creating shortcuts…",
            "Opening Salve…",
            "Preview complete",
        ]
    };
    steps[if progress < 0.17 {
        0
    } else if progress < 0.74 {
        1
    } else if progress < 0.87 {
        2
    } else if progress < 1. {
        3
    } else {
        4
    }]
}
struct Scene {
    base: Pixmap,
    frame: Pixmap,
    font: Font,
    pt: bool,
    last: u32,
}
impl Scene {
    fn new(pt: bool) -> Result<Self> {
        let font = Font::from_bytes(
            include_bytes!("../../../design/fonts/Manrope.ttf") as &[u8],
            Default::default(),
        )
        .map_err(anyhow::Error::msg)?;
        let mut base = Pixmap::new(W as u32, H as u32).context("Frame size")?;
        base.fill(color(PAPER));
        sprite(&mut base, &scaled(include_bytes!("../../../design/brand/te.png"), 226, 226)?, 240, 2);
        sprite(
            &mut base,
            &scaled(include_bytes!("../../../design/brand/logo-light.png"), 286, 84)?
                .clone_rect(tiny_skia::IntRect::from_xywh(85, 0, 201, 84).context("Logo bounds")?)
                .context("Wordmark")?,
            29,
            67,
        );
        rect(&mut base, 0., 215., W as f32, 93., INK);
        label(
            &mut base,
            &font,
            if pt { "PRÉVIA   /   ALFA" } else { "PREVIEW   /   ALPHA" },
            32,
            40,
            12.,
            INK,
        );
        label(
            &mut base,
            &font,
            if pt { "Nenhum arquivo será instalado." } else { "No files will be installed." },
            32,
            170,
            13.,
            INK,
        );
        label(&mut base, &font, "×", 488, 30, 24., INK);
        Ok(Self { frame: base.clone(), base, font, pt, last: u32::MAX })
    }
    fn render(&mut self, t: f32) -> &Pixmap {
        let progress = (t / DURATION).clamp(0., 1.);
        let percent = (progress * 100.) as u32;
        if self.last != percent {
            rect(&mut self.base, 0., 215., W as f32, 93., INK);
            label(&mut self.base, &self.font, status(progress, self.pt), 32, 257, 18., PAPER);
            label(
                &mut self.base,
                &self.font,
                &format!("{percent}%"),
                if percent == 100 { 442 } else { 453 },
                257,
                16.,
                GOLD,
            );
            self.last = percent;
        }
        let p = &mut self.frame;
        p.data_mut().copy_from_slice(self.base.data());
        // Three expanding calls from the beak. The tiles stay anchored.
        for i in 0..3 {
            let phase = (t * 0.62 - i as f32 * 0.17).rem_euclid(1.);
            let r = phase * 22.;
            let size = (phase * std::f32::consts::PI).sin() * 3.5;
            for (dx, dy) in [(0.87, -0.5), (1., -0.09)] {
                disk(p, 456. + r * dx, 41. + r * dy + if dy < -0.2 { -12. } else { 6. }, size, 0xf76718);
            }
        }
        // A three-beat reply above the wing, timed to the call of a kiskadee.
        for (i, (x, y)) in [(228., 58.), (253., 38.), (279., 23.)].into_iter().enumerate() {
            let beat = (t * 0.62 - i as f32 * 0.13).rem_euclid(1.);
            let pulse = (beat * std::f32::consts::PI).sin().powi(3);
            let d = 3. + 7. * pulse;
            let mut star = PathBuilder::new();
            star.move_to(x, y - d);
            star.quad_to(x, y, x + d * 0.8, y);
            star.quad_to(x, y, x, y + d);
            star.quad_to(x, y, x - d * 0.8, y);
            star.quad_to(x, y, x, y - d);
            if let Some(path) = star.finish() {
                p.fill_path(
                    &path,
                    &brush(if i == 1 { 0xf76718 } else { 0xffb500 }),
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        }
        for (n, c) in [(456., 0x315759), (456. * progress, GOLD)] {
            if n > 0. {
                rect(p, 32., 277., n, 6., c);
                disk(p, 32., 280., 3., c);
                disk(p, 32. + n, 280., 3., c);
            }
        }
        p
    }
}
#[cfg(windows)]
fn portuguese() -> bool {
    // SAFETY: No arguments or pointers. Reads the user's UI language.
    unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() & 0x3ff == 22 }
}
#[cfg(not(windows))]
fn portuguese() -> bool {
    std::env::var("LANG").is_ok_and(|s| s.starts_with("pt"))
}
fn main() -> Result<()> {
    let mut scene = Scene::new(portuguese())?;
    let mut window = Window::new(
        "Salve · Setup preview",
        W,
        H,
        WindowOptions { none: true, title: false, borderless: true, ..Default::default() },
    )?;
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
        // SAFETY: Both constants are valid screen metric indexes.
        let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        window.set_position((w as isize - W as isize) / 2, (h as isize - H as isize) / 2);
    }
    window.set_target_fps(60);
    let mut buffer = vec![0u32; W * H];
    let start = Instant::now();
    while window.is_open() && !window.is_key_down(Key::Escape) {
        let t = start.elapsed().as_secs_f32();
        if t > DURATION + 1.5
            || (window.get_mouse_down(MouseButton::Left)
                && window.get_mouse_pos(MouseMode::Discard).is_some_and(|(x, y)| x >= 474. && y < 46.))
        {
            break;
        }
        for (v, rgb) in buffer.iter_mut().zip(scene.render(t).pixels()) {
            *v = u32::from_be_bytes([0, rgb.red(), rgb.green(), rgb.blue()]);
        }
        window.update_with_buffer(&buffer, W, H)?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview() -> Result<()> {
        let mut en = Scene::new(false)?;
        let first = en.render(0.).clone();
        assert_ne!(first.data(), en.render(3.).data());
        assert_eq!(status(0.8, false), "Creating shortcuts…");
        assert_eq!(status(0.9, true), "Abrindo o Salve…");
        let mut scene = Scene::new(true)?;
        for t in [0., 3.5, DURATION, DURATION + 1.] {
            let p = scene.render(t);
            assert!(p.pixels().iter().all(|v| v.alpha() == 255));
            if t == 3.5
                && let Some(path) = std::env::var_os("SALVE_PREVIEW_PNG")
            {
                p.save_png(path)?;
            }
        }
        assert_eq!(status(1., false), "Preview complete");
        assert_eq!(status(0., true), "Preparando o Salve…");
        Ok(())
    }
}
