//! Edit the same Markdown that is sent to Matrix. Input ranges are UTF-8 bytes.
use super::*;
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Inline {
    Bold,
    Italic,
    Strike,
    Code,
    Spoiler,
}

struct Change {
    range: Range<usize>,
    insert: String,
    select: Range<usize>,
}

impl Inline {
    fn label(self, t: &Texts) -> (&'static str, &'static str) {
        match self {
            Self::Bold => (t.format_bold, "Ctrl B"),
            Self::Italic => (t.format_italic, "Ctrl I"),
            Self::Strike => (t.format_strike, "Ctrl Shift X"),
            Self::Code => (t.format_code, "Ctrl Shift E"),
            Self::Spoiler => (t.format_spoiler, "Ctrl Shift Y"),
        }
    }

    fn change(self, value: &str, range: Range<usize>) -> Option<Change> {
        let selected = value.get(range.clone())?;
        let trimmed = selected.trim();
        let start = range.start + (selected.len() - selected.trim_start().len());
        let end = start + trimmed.len();
        let mark: Cow<'static, str> = match self {
            Self::Bold => "**".into(),
            Self::Italic => "*".into(),
            Self::Strike => "~~".into(),
            Self::Spoiler => "||".into(),
            Self::Code => {
                // A code span needs a longer fence than any run of backticks inside.
                let mut width = 1;
                let mut run = 0;
                for b in trimmed.bytes() {
                    run = if b == b'`' { run + 1 } else { 0 };
                    width = width.max(run + 1);
                }
                if width == 1 { "`".into() } else { "`".repeat(width).into() }
            }
        };
        let padding = self == Self::Code && (trimmed.starts_with('`') || trimmed.ends_with('`'));
        let inset = mark.len() + usize::from(padding);
        let prefix = &value[..start];
        let suffix = &value[end..];
        let outside = if padding {
            prefix.strip_suffix(' ').zip(suffix.strip_prefix(' '))
        } else {
            Some((prefix, suffix))
        };
        // Italic and bold share a delimiter. Inside **bold**, Ctrl I should
        // produce ***both***, while another Ctrl I should restore **bold**.
        let wrapped = outside.is_some_and(|(left, right)| {
            if !left.ends_with(mark.as_ref()) || !right.starts_with(mark.as_ref()) {
                return false;
            }
            if self == Self::Italic {
                let l = left.len() - left.trim_end_matches('*').len();
                let r = right.len() - right.trim_start_matches('*').len();
                return l.min(r) % 2 == 1;
            }
            true
        });
        if wrapped {
            return Some(Change {
                range: start - inset..end + inset,
                insert: trimmed.to_owned(),
                select: start - inset..end - inset,
            });
        }
        let space = if padding { " " } else { "" };
        Some(Change {
            range: start..end,
            insert: format!("{mark}{space}{trimmed}{space}{mark}"),
            select: start + inset..end + inset,
        })
    }
}

impl Salve {
    pub(super) fn format_key(&self, e: &gpui_kit::KeyDownEvent, w: &mut Window, cx: &mut Cx) -> bool {
        let k = &e.keystroke;
        if self.dialog.is_some() || !k.modifiers.control || k.modifiers.alt || k.modifiers.platform {
            return false;
        }
        let style = match (k.key.as_str(), k.modifiers.shift) {
            ("b", false) => Inline::Bold,
            ("i", false) => Inline::Italic,
            ("x", true) => Inline::Strike,
            ("e", true) => Inline::Code,
            ("y", true) => Inline::Spoiler,
            _ => return false,
        };
        let thread = self.page == Page::Chat
            && self.desk.pane == Some(Pane::Thread)
            && self.fields[&Field::ThreadReply].focus_handle(cx).is_focused(w);
        if !(thread || self.chat_visible() && self.composer.focus_handle(cx).is_focused(w)) {
            return false;
        }
        self.apply_style(thread, style, w, cx);
        true
    }

    fn apply_style(&self, thread: bool, style: Inline, w: &mut Window, cx: &mut Cx) {
        // The single-line input and textarea have distinct GPUI state types.
        // Use one atomic replace so Undo restores the original text.
        if thread {
            self.fields[&Field::ThreadReply].update(cx, |input, cx| {
                if input.is_composing() {
                    return;
                }
                let selection = input.selected_range();
                let reversed = input.is_selection_reversed();
                let Some(change) = style.change(&input.value(), selection) else { return };
                input.focus(w, cx);
                input.set_selected_range(change.range, cx);
                input.replace(change.insert, w, cx);
                input.set_selected_range_with_direction(change.select, reversed, cx);
            });
        } else {
            self.composer.update(cx, |input, cx| {
                if input.is_composing() {
                    return;
                }
                let selection = input.selected_range();
                let reversed = input.is_selection_reversed();
                let Some(change) = style.change(&input.value(), selection) else { return };
                input.focus(w, cx);
                input.set_selected_range(change.range, cx);
                input.replace(change.insert, w, cx);
                input.set_selected_range_with_direction(change.select, reversed, cx);
            });
        }
    }

    pub(super) fn format_bar(&self, thread: bool, menu: bool) -> Div {
        let p = self.p;
        let labels = !menu && self.width >= 1100. && self.desk.pane.is_none() && self.page == Page::Chat;
        let mut bar = row().gap_1().py_1().when(!menu, |d| d.bg(rgb(p.panel)).px_2().rounded(px(15.)).mb_1());
        for style in [Inline::Bold, Inline::Italic, Inline::Strike, Inline::Code, Inline::Spoiler] {
            let (title, shortcut) = style.label(self.t);
            let glyph = match style {
                Inline::Bold => bold("B", 17., p.fg),
                Inline::Italic => label("I", 17., p.fg).italic(),
                Inline::Strike => label("S", 17., p.fg).line_through(),
                Inline::Code => bold("</>", 14., p.fg),
                Inline::Spoiler => center().child(icon("eye-off", 17., p.fg)),
            };
            let btn = self
                .hit(format!("format-{menu}-{shortcut}"), title, move |s, w, cx| {
                    s.desk.text_menu = None;
                    s.apply_style(thread, style, w, cx);
                })
                .h(px(if menu { 36. } else { 40. }))
                .justify_center()
                .child(glyph)
                .when(labels, |d| d.px_3().gap_2().child(label(title, 13., p.sub)))
                .when(!labels, |d| d.w(px(if menu { 36. } else { 40. })));
            bar = bar.child(self.with_tip(btn, format!("{title} · {shortcut}").into()));
        }
        if !menu {
            bar = bar.child(space()).child(
                self.tool("x", self.t.close, |s, w, cx| {
                    s.desk.formatting = false;
                    s.composer.update(cx, |i, cx| i.focus(w, cx));
                })
                .id("hide-format"),
            );
        }
        bar
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toggle(value: &str, range: Range<usize>, style: Inline) -> (String, Range<usize>) {
        let change = style.change(value, range).expect("valid UTF-8 selection");
        let mut result = value.to_owned();
        result.replace_range(change.range, &change.insert);
        (result, change.select)
    }

    #[test]
    fn inline_keeps_accents_emoji_and_outer_whitespace() {
        let value = "Olá,  Bia 💛 !";
        let start = "Olá,".len();
        for style in [Inline::Bold, Inline::Italic, Inline::Strike, Inline::Code, Inline::Spoiler] {
            let (marked, range) = toggle(value, start..value.len() - 1, style);
            assert_eq!(&marked[range.clone()], "Bia 💛");
            assert_eq!(toggle(&marked, range, style).0, value);
        }
        assert!(Inline::Bold.change(value, 3..5).is_none());
    }

    #[test]
    fn nesting_and_empty_caret_can_be_undone() {
        let (both, selection) = toggle("**olá**", 2..6, Inline::Italic);
        assert_eq!(both, "***olá***");
        assert_eq!(toggle(&both, selection.clone(), Inline::Italic).0, "**olá**");
        assert_eq!(toggle(&both, selection, Inline::Bold).0, "*olá*");
        let (empty, caret) = toggle("abc", 1..1, Inline::Bold);
        assert_eq!(empty, "a****bc");
        assert_eq!(caret, 3..3);
        assert_eq!(toggle(&empty, caret, Inline::Bold).0, "abc");
    }

    #[test]
    fn code_can_contain_backticks() {
        let (code, selected) = toggle("`hi`", 0..4, Inline::Code);
        assert_eq!(code, "`` `hi` ``");
        assert_eq!(toggle(&code, selected, Inline::Code).0, "`hi`");
    }
}
