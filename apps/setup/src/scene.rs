//! The animated coastal scene behind installation and removal.

use anyhow::{Context as _, Result, anyhow};
use fontdue::Font;
use tiny_skia::{
    Color, FillRule, FilterQuality, IntRect, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Transform,
};

/// Size at 100% display scaling.
pub(crate) const WIDTH: f32 = 648.;
pub(crate) const HEIGHT: f32 = 326.;

const INK: u32 = 0x002f33;
const GOLD: u32 = 0xffcf06;
const PAPER: u32 = 0xfff2dc;
const MIST: u32 = 0xb9d8ce;
const TRACK: u32 = 0x315759;
const GLINT: u32 = 0xffebb7;

const ART: &[u8] = include_bytes!("../art.png");
const ART_HEIGHT: f32 = 216.;
const LOGO: &[u8] = include_bytes!("../../../design/brand/logo-dark.png");
const FONT: &[u8] = include_bytes!("../../../design/fonts/Manrope.ttf");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Installing,
    Opening,
    Removing,
    Removed,
    InstallFailed,
    DiskFull,
    RemoveFailed,
}

impl Phase {
    /// Headline and detail.
    fn text(self, portuguese: bool) -> [&'static str; 2] {
        match (self, portuguese) {
            (Self::Installing, true) => ["Instalando o Salve…", "Leva só alguns segundos."],
            (Self::Installing, false) => ["Installing Salve…", "This takes just a few seconds."],
            (Self::Opening, true) => ["Abrindo o Salve…", "Tudo pronto."],
            (Self::Opening, false) => ["Opening Salve…", "All set."],
            (Self::Removing, true) => ["Removendo o Salve…", "Leva só alguns segundos."],
            (Self::Removing, false) => ["Removing Salve…", "This takes just a few seconds."],
            (Self::Removed, true) => {
                ["O Salve foi removido", "Suas preferências continuam neste computador."]
            }
            (Self::Removed, false) => ["Salve was removed", "Your preferences remain on this computer."],
            (Self::InstallFailed, true) => {
                ["Não foi possível instalar o Salve", "Baixe o instalador de novo e tente outra vez."]
            }
            (Self::InstallFailed, false) => {
                ["Could not install Salve", "Download the installer again and retry."]
            }
            (Self::DiskFull, true) => ["Falta espaço no disco", "Libere espaço e abra o instalador de novo."],
            (Self::DiskFull, false) => {
                ["Not enough disk space", "Free up some space and open the installer again."]
            }
            (Self::RemoveFailed, true) => {
                ["Não foi possível remover o Salve", "Reinicie o Windows e tente outra vez."]
            }
            (Self::RemoveFailed, false) => ["Could not remove Salve", "Restart Windows and try again."],
        }
    }
}

/// A pixmap addressed in units of 100% display scaling.
struct Canvas {
    pixels: Pixmap,
    scale: f32,
}

impl Canvas {
    fn new(scale: f32) -> Result<Self> {
        let size = |length: f32| (length * scale).round() as u32;
        let pixels = Pixmap::new(size(WIDTH), size(HEIGHT)).context("window size")?;
        Ok(Self { pixels, scale })
    }

    fn transform(&self) -> Transform {
        Transform::from_scale(self.scale, self.scale)
    }

    fn rect(&mut self, x: f32, y: f32, width: f32, height: f32, color: u32) {
        if let Some(rect) = Rect::from_xywh(x, y, width, height) {
            self.pixels.fill_rect(rect, &brush(color), self.transform(), None);
        }
    }

    fn fill(&mut self, path: PathBuilder, color: u32) {
        if let Some(path) = path.finish() {
            self.pixels.fill_path(&path, &brush(color), FillRule::Winding, self.transform(), None);
        }
    }

    fn disk(&mut self, x: f32, y: f32, radius: f32, color: u32) {
        let mut path = PathBuilder::new();
        path.push_circle(x, y, radius);
        self.fill(path, color);
    }

    fn image(&mut self, image: &Pixmap, x: f32, y: f32, width: f32) {
        let factor = width / image.width() as f32;
        let paint = PixmapPaint { quality: FilterQuality::Bicubic, ..PixmapPaint::default() };
        let transform = self.transform().pre_translate(x, y).pre_scale(factor, factor);
        self.pixels.draw_pixmap(0, 0, image.as_ref(), &paint, transform, None);
    }

    /// Draw one line of text with its baseline at `y`.
    fn label(&mut self, font: &Font, text: &str, x: f32, y: f32, size: f32, color: u32) {
        let (width, height) = (self.pixels.width() as i32, self.pixels.height() as i32);
        let target = rgb(color);
        let baseline = (y * self.scale).round() as i32;
        let mut cursor = x * self.scale;
        for character in text.chars() {
            let (metrics, coverage) = font.rasterize(character, size * self.scale);
            for (index, alpha) in coverage.into_iter().enumerate() {
                let column = cursor.round() as i32 + metrics.xmin + (index % metrics.width) as i32;
                let row = baseline - metrics.ymin - metrics.height as i32 + (index / metrics.width) as i32;
                if !(0..width).contains(&column) || !(0..height).contains(&row) {
                    continue;
                }
                let start = 4 * (row as usize * width as usize + column as usize);
                let pixel = &mut self.pixels.data_mut()[start..start + 3];
                for (channel, target) in pixel.iter_mut().zip(target) {
                    let [old, new, alpha] = [*channel, target, alpha].map(u16::from);
                    *channel = ((new * alpha + old * (255 - alpha)) / 255) as u8;
                }
            }
            cursor += metrics.advance_width;
        }
    }
}

fn rgb(color: u32) -> [u8; 3] {
    let [_, red, green, blue] = color.to_be_bytes();
    [red, green, blue]
}

fn brush(color: u32) -> Paint<'static> {
    let [red, green, blue] = rgb(color);
    let mut paint = Paint::default();
    paint.set_color_rgba8(red, green, blue, 255);
    paint
}

pub(crate) struct Scene {
    /// Everything that changes only with the phase.
    base: Canvas,
    frame: Canvas,
    font: Font,
    portuguese: bool,
    phase: Phase,
}

impl Scene {
    pub(crate) fn new(scale: f32, portuguese: bool, phase: Phase) -> Result<Self> {
        let font =
            Font::from_bytes(FONT, fontdue::FontSettings::default()).map_err(|error| anyhow!(error))?;
        let mut base = Canvas::new(scale)?;
        let [red, green, blue] = rgb(INK);
        base.pixels.fill(Color::from_rgba8(red, green, blue, 255));
        base.image(&Pixmap::decode_png(ART)?, 0., 0., WIDTH);
        // Interpolation can leave a translucent row at the lower edge of the art.
        base.rect(0., ART_HEIGHT - 1., WIDTH, HEIGHT - ART_HEIGHT + 1., INK);
        let logo = Pixmap::decode_png(LOGO)?;
        // Keep the wordmark. The bird is already in the scene.
        let symbol = logo.width() * 3 / 10;
        let word = IntRect::from_xywh(symbol as i32, 0, logo.width() - symbol, logo.height())
            .and_then(|bounds| logo.clone_rect(bounds))
            .context("wordmark")?;
        base.image(&word, 24., 230., 117.);
        base.label(&font, if portuguese { "ALFA" } else { "ALPHA" }, 27., 286., 12., GOLD);
        base.disk(625., 22., 14., INK);
        base.label(&font, "×", 619., 28., 20., PAPER);
        let frame = Canvas { pixels: base.pixels.clone(), scale };
        let mut scene = Self { base, frame, font, portuguese, phase };
        scene.show(phase);
        Ok(scene)
    }

    pub(crate) fn show(&mut self, phase: Phase) {
        self.phase = phase;
        let [headline, detail] = phase.text(self.portuguese);
        self.base.rect(155., ART_HEIGHT, WIDTH - 155., HEIGHT - ART_HEIGHT, INK);
        self.base.label(&self.font, headline, 178., 256., 17., PAPER);
        self.base.label(&self.font, detail, 178., 284., 14., MIST);
    }

    pub(crate) fn phase(&self) -> Phase {
        self.phase
    }

    /// Draw a frame `time` seconds after the start with the bar filled up to `progress`.
    pub(crate) fn render(&mut self, time: f32, progress: f32) -> &Pixmap {
        let frame = &mut self.frame;
        frame.pixels.data_mut().copy_from_slice(self.base.pixels.data());
        // Ripples travel across the bay and the kiskadee sings three notes.
        for index in 0..6 {
            let age = (time * 0.43 + index as f32 * 0.39).fract();
            let width = 14. * (age * std::f32::consts::PI).sin();
            let (x, y) = (389. + (index * 31 % 80) as f32 + age * 9., 144. + (index * 7 % 18) as f32);
            frame.rect(x, y, width, 1., GLINT);
        }
        for index in 0..3 {
            let beat = (time * 0.58 - index as f32 * 0.16).rem_euclid(1.);
            let (x, y) = (485. - beat * 42., 90. - beat * 14. + (index as f32 - 1.) * 8.);
            let size = 5. * (beat * std::f32::consts::PI).sin();
            let mut star = PathBuilder::new();
            star.move_to(x, y - size);
            for (dx, dy) in [(0.8, 0.), (0., 1.), (-0.8, 0.), (0., -1.)] {
                star.quad_to(x, y, x + size * dx, y + size * dy);
            }
            frame.fill(star, INK);
        }
        for (width, color) in [(WIDTH - 56., TRACK), ((WIDTH - 56.) * progress.clamp(0., 1.), GOLD)] {
            if width > 0. {
                frame.rect(28., 303., width, 5., color);
                frame.disk(28., 305.5, 2.5, color);
                frame.disk(28. + width, 305.5, 2.5, color);
            }
        }
        &frame.pixels
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHASES: [Phase; 7] = [
        Phase::Installing,
        Phase::Opening,
        Phase::Removing,
        Phase::Removed,
        Phase::InstallFailed,
        Phase::DiskFull,
        Phase::RemoveFailed,
    ];

    /// Set `SALVE_SETUP_PNG` to a directory to review the frames.
    #[test]
    fn every_phase_is_legible_and_opaque() {
        let output = std::env::var_os("SALVE_SETUP_PNG").map(std::path::PathBuf::from);
        for (scale, portuguese) in [(1., true), (1., false), (1.5, true)] {
            let mut scene = Scene::new(scale, portuguese, Phase::Installing).unwrap();
            for phase in PHASES {
                scene.show(phase);
                // Scaling does not change how the text fits.
                if scale == 1. {
                    for line in phase.text(portuguese) {
                        let size = if line == phase.text(portuguese)[0] { 17. } else { 14. };
                        let width: f32 =
                            line.chars().map(|c| scene.font.metrics(c, size).advance_width).sum();
                        assert!(178. + width < WIDTH - 20., "{line}");
                    }
                }
                let frame = scene.render(1.4, 0.6);
                assert!(frame.pixels().iter().all(|pixel| pixel.alpha() == 255));
                if let Some(output) = &output {
                    frame.save_png(output.join(format!("{phase:?}-{portuguese}-{scale}.png"))).unwrap();
                }
            }
            let first = scene.render(0., 0.6).clone();
            assert_ne!(first.data(), scene.render(1.4, 0.6).data(), "the scene is not animated");
        }
    }
}
