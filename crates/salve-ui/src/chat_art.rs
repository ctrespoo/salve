//! Chat patterns and bubble colors are local display preferences.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Art {
    Backyard,
    Coast,
    Forest,
    Festival,
}

impl Art {
    const ALL: [Self; 4] = [Self::Backyard, Self::Coast, Self::Forest, Self::Festival];

    pub(super) fn load(key: Option<&str>) -> Self {
        Self::ALL.into_iter().find(|art| Some(art.key()) == key).unwrap_or(Self::Backyard)
    }

    fn key(self) -> &'static str {
        match self {
            Self::Backyard => "backyard",
            Self::Coast => "coast",
            Self::Forest => "forest",
            Self::Festival => "festival",
        }
    }

    fn label(self, t: &Texts) -> &'static str {
        match self {
            Self::Backyard => t.chat_yard,
            Self::Coast => t.chat_coast,
            Self::Forest => t.chat_forest,
            Self::Festival => t.chat_festival,
        }
    }

    pub(super) fn image(self) -> &'static str {
        match self {
            Self::Backyard => "art/quintal.png",
            Self::Coast => "art/orla.png",
            Self::Forest => "art/folhagem.png",
            Self::Festival => "art/arraial.png",
        }
    }

    fn swatch(self) -> &'static str {
        match self {
            Self::Backyard => "art/quintal-swatch.png",
            Self::Coast => "art/orla-swatch.png",
            Self::Forest => "art/folhagem-swatch.png",
            Self::Festival => "art/arraial-swatch.png",
        }
    }

    pub(super) fn paper(self, p: Palette) -> u32 {
        match (self, p.bg == WHITE) {
            (Self::Backyard, _) => p.bg,
            (Self::Coast, false) => 0x182530,
            (Self::Coast, true) => 0xf2f9ff,
            (Self::Forest, false) => 0x192925,
            (Self::Forest, true) => 0xf2faf5,
            (Self::Festival, false) => 0x282034,
            (Self::Festival, true) => 0xfbf6ff,
        }
    }

    pub(super) fn bubble(self, base: Palette) -> u32 {
        match (self, base.bg == WHITE) {
            (Self::Backyard, _) => base.mine,
            (Self::Coast, false) => 0x204458,
            (Self::Coast, true) => 0xcfecfa,
            (Self::Forest, false) => 0x1e443c,
            (Self::Forest, true) => 0xc9f0df,
            (Self::Festival, false) => 0x4b3658,
            (Self::Festival, true) => 0xefe0ff,
        }
    }
}

impl Salve {
    pub(super) fn chat_colors(&self) -> Div {
        let p = Palette::new(self.light());
        let columns = if self.width < 960. { 2 } else { 4 };
        col().gap_2().children(Art::ALL.chunks(columns).map(|group| {
            row().gap_2().children(group.iter().copied().map(|art| {
                let name = art.label(self.t);
                let active = art == self.art;
                self.hit(format!("chat-art-{}", art.key()), name, move |s, _, cx| {
                    s.art = art;
                    s.p.mine = art.bubble(Palette::new(s.light()));
                    s.save_preference("chat_art", art.key());
                    cx.notify();
                })
                .flex_col()
                .items_stretch()
                .gap_2()
                .min_w_0()
                .flex_1()
                .p_2()
                .rounded(px(15.))
                .border_2()
                .border_color(rgb(if active { p.accent } else { p.line }))
                .bg(rgb(p.panel))
                .child(
                    col()
                        .relative()
                        .h(px(65.))
                        .p_2()
                        .justify_center()
                        .gap_2()
                        .rounded(px(9.))
                        .overflow_hidden()
                        .bg(rgb(if self.wallpaper { art.paper(p) } else { p.bg }))
                        .when(self.wallpaper, |d| {
                            d.child(
                                img(art.swatch())
                                    .absolute()
                                    .inset_0()
                                    .size_full()
                                    .object_fit(ObjectFit::Cover),
                            )
                        })
                        .child(div().w_1_2().h(px(15.)).rounded(px(8.)).rounded_bl(px(2.)).bg(rgb(p.soft)))
                        .child(
                            row().justify_end().child(
                                row()
                                    .w_2_3()
                                    .px_1()
                                    .justify_end()
                                    .h(px(20.))
                                    .rounded(px(9.))
                                    .rounded_br(px(2.))
                                    .bg(rgb(art.bubble(p)))
                                    .child(icon("check-check", 13., p.accent)),
                            ),
                        ),
                )
                .child(
                    row().gap_1().child(bold(name, 13., p.fg).min_w_0().flex_1().truncate()).child(icon(
                        if active { "circle-check" } else { "circle" },
                        16.,
                        if active { p.accent } else { p.sub },
                    )),
                )
            }))
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn luminance(rgb: u32) -> f64 {
        let channel = |n: u32| {
            let value = f64::from(n & 255) / 255.;
            if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * channel(rgb >> 16) + 0.7152 * channel(rgb >> 8) + 0.0722 * channel(rgb)
    }

    #[test]
    fn each_pattern_keeps_message_time_and_read_checks_visible() {
        assert_eq!(Art::load(Some("future")), Art::Backyard);
        for art in Art::ALL {
            assert_eq!(Art::load(Some(art.key())), art);
            for light in [false, true] {
                let p = Palette::new(light);
                let bg = luminance(art.bubble(p));
                for text in [p.fg, p.sub, p.accent] {
                    let fg = luminance(text);
                    let contrast = (fg.max(bg) + 0.05) / (fg.min(bg) + 0.05);
                    assert!(contrast >= 4.5, "{art:?}, light={light}, {text:#x}, ratio={contrast}");
                }
            }
        }
    }
}
