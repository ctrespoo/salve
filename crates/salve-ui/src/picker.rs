use super::*;
use std::sync::OnceLock;

struct Emoji {
    group: usize,
    glyph: &'static str,
    pt: &'static str,
    en: &'static str,
    tags: &'static str,
    skins: Vec<&'static str>,
}
impl Emoji {
    fn value(&self, tone: usize) -> &'static str {
        self.skins.get(tone.wrapping_sub(1)).copied().unwrap_or(self.glyph)
    }
    fn label(&self, l: Language) -> &'static str {
        if l == Language::PT_BR { self.pt } else { self.en }
    }
}
pub(super) use salve_api::text::search_key as fold;
// This also applies to browsers on Windows, where querying the fallback font is unreliable.
pub(super) fn missing_face(s: &str) -> bool {
    s.contains(['🫩', '🫫'])
}
pub(super) fn display_faces(text: &str, lang: Language) -> std::borrow::Cow<'_, str> {
    if !missing_face(text) {
        return text.into();
    }
    let mut shown = String::with_capacity(text.len());
    for ch in text.chars() {
        if matches!(ch, '🫩' | '🫫')
            && let Some(e) = catalog().iter().find(|e| e.glyph.starts_with(ch))
        {
            shown.push('(');
            shown.push_str(e.label(lang));
            shown.push(')');
        } else {
            shown.push(ch)
        }
    }
    shown.into()
}
fn emoji_hover(
    weak: WeakEntity<Salve>,
    value: &'static str,
    title: &'static str,
) -> impl Fn(&bool, &mut Window, &mut App) {
    move |over, _, cx| {
        let _ = weak.update(cx, |s, cx| {
            if *over {
                s.desk.emoji_hover = Some((value, title));
            } else if s.desk.emoji_hover == Some((value, title)) {
                s.desk.emoji_hover = None;
            }
            cx.notify()
        });
    }
}
fn catalog() -> &'static [Emoji] {
    static ALL: OnceLock<Vec<Emoji>> = OnceLock::new();
    ALL.get_or_init(|| {
        include_str!("emoji.tsv")
            .lines()
            .filter_map(|row| {
                let mut f = row.split('\t');
                Some(Emoji {
                    group: f.next()?.parse().ok()?,
                    glyph: f.next()?,
                    pt: f.next()?,
                    en: f.next()?,
                    tags: f.next()?,
                    skins: f.collect(),
                })
            })
            .collect()
    })
}
fn rank(e: &Emoji, q: &str) -> u8 {
    if q.is_empty() {
        return 6;
    }
    if e.glyph == q
        || e.tags.split_whitespace().next_back().is_some_and(|aliases| aliases.split(',').any(|s| s == q))
    {
        return 0;
    }
    if e.glyph == "❤️" && ("coracao".starts_with(q) || "heart".starts_with(q)) {
        return 1;
    }
    if !e.tags.contains(q) {
        return 6;
    }
    if e.tags.starts_with(q) || fold(e.pt).starts_with(q) {
        return 2;
    }
    if e.tags.split([' ', ',']).any(|tag| tag == q) {
        return 3;
    }
    if e.tags.split([' ', ',']).any(|tag| tag.starts_with(q)) {
        return 4;
    }
    5
}
fn ranked(q: &str) -> impl Iterator<Item = &'static Emoji> {
    let mut found: Vec<_> = catalog()
        .iter()
        .filter_map(|e| {
            let score = rank(e, q);
            (score < 6).then_some((score, e))
        })
        .collect();
    found.sort_by_key(|(score, _)| *score);
    found.into_iter().map(|(_, e)| e)
}
fn has_tag(text: &str, tag: &str) -> bool {
    text.match_indices(tag).any(|(i, _)| {
        text[..i].chars().next_back().is_none_or(|c| !c.is_alphanumeric())
            && text[i + tag.len()..].chars().next().is_none_or(|c| !c.is_alphanumeric() && c != '_')
    })
}
enum Choice {
    Emoji,
    Everyone,
    Member(Person),
    Shortcut(shortcuts::Shortcut),
}
struct Suggestion {
    value: SharedString,
    label: SharedString,
    choice: Choice,
}
impl Salve {
    pub(super) fn mentions(&self, text: &str) -> Mentions {
        let mut people = Vec::new();
        for v in self.desk.tagged.iter().chain(match &self.compose {
            Compose::Edit(m, _) => m.mentions.iter(),
            _ => [].iter(),
        }) {
            if has_tag(text, &format!("@{}", v.name)) && !people.iter().any(|p: &Person| p.id == v.id) {
                people.push(v.clone())
            }
        }
        Mentions {
            people,
            everyone: self.current().is_some_and(|r| r.permissions.mention_everyone)
                && (has_tag(text, "@sala") || has_tag(text, "@room")),
        }
    }
    pub(super) fn focus_palette(&self, w: &mut Window, cx: &mut Cx) {
        self.fields[&Field::PaletteQuery].update(cx, |i, cx| i.focus(w, cx))
    }
    pub(super) fn remember(&mut self, key: &str) {
        self.desk.recent.retain(|s| s != key);
        self.desk.recent.insert(0, key.to_string());
        self.desk.recent.truncate(32);
        self.save_preference("recent", &self.desk.recent.join(" "))
    }
    fn use_emoji(&mut self, value: &str, id: Option<&MessageId>, w: &mut Window, cx: &mut Cx) {
        self.remember(value);
        let keep = id.is_none() && w.modifiers().shift;
        if !keep {
            self.close(w, cx);
        }
        if let Some(id) = id {
            if let Some(room) = self.chat.clone() {
                self.send(Command::ToggleReaction { room, message: id.clone(), key: value.into() })
            }
        } else {
            self.composer.update(cx, |i, cx| {
                if !keep {
                    i.focus(w, cx);
                }
                i.replace(value.to_string(), w, cx)
            });
            if keep {
                self.focus_palette(w, cx)
            }
        }
    }
    fn supported(&self, key: &str, cx: &App) -> bool {
        if missing_face(key) {
            return false;
        }
        if self.platform.kind() != PlatformKind::Windows {
            return true;
        }
        // DirectWrite sometimes returns the missing-glyph box instead of None.
        let sys = cx.text_system();
        let font = sys.resolve_font(&gpui_kit::font("Segoe UI Emoji"));
        key.chars().filter(|c| *c as u32 >= 0x1f000).all(|ch| {
            !matches!(
                ch,
                '🫪' | '🫯'
                    | '🫹'
                    | '🫺'
                    | '🫈'
                    | '🫍'
                    | '🫌'
                    | '🫝'
                    | '🛘'
                    | '🛙'
                    | '🪋'
                    | '🪊'
                    | '🪎'
                    | '🪌'
                    | '🪍'
                    | '🫟'
                    | '🫜'
                    | '🫆'
                    | '🪏'
                    | '🪉'
                    | '🪾'
            ) && sys
                .typographic_bounds(font, px(24.), ch)
                .is_ok_and(|bounds| Some(bounds) != sys.typographic_bounds(font, px(24.), '\u{10ffff}').ok())
        })
    }
    fn emoji_results(&self, q: &str, cx: &App) -> Vec<(&'static str, &'static str)> {
        if !q.is_empty() {
            ranked(q)
                .map(|e| (e.value(self.desk.tone), e.label(self.lang)))
                .filter(|(s, _)| self.supported(s, cx))
                .collect()
        } else if self.desk.group == 10 {
            self.desk
                .recent
                .iter()
                .filter_map(|key| {
                    catalog().iter().find_map(|e| {
                        std::iter::once(e.glyph)
                            .chain(e.skins.iter().copied())
                            .find(|s| *s == key)
                            .map(|v| (v, e.label(self.lang)))
                    })
                })
                .filter(|(s, _)| self.supported(s, cx))
                .collect()
        } else {
            catalog()
                .iter()
                .filter(|e| e.group == self.desk.group)
                .map(|e| (e.value(self.desk.tone), e.label(self.lang)))
                .filter(|(s, _)| self.supported(s, cx))
                .collect()
        }
    }
    pub(super) fn emoji_picker(&self, msg: Option<&MessageId>, cx: &App) -> Div {
        let p = self.p;
        let t = self.t;
        let q = fold(self.value(Field::PaletteQuery, cx).trim());
        let mut tabs = row().justify_between();
        let mut name = t.results;
        for (i, key, title) in [
            (10, "🕘", t.recent),
            (0, "😀", t.faces),
            (1, "👋", t.people_label),
            (3, "🐶", t.animals),
            (4, "🍕", t.food),
            (5, "🚗", t.travel),
            (6, "🎮", t.games),
            (7, "💡", t.objects),
            (8, "💛", t.symbols),
            (9, "🏳️", t.flags),
        ] {
            let active = i == self.desk.group && q.is_empty();
            if active {
                name = title
            }
            let weak = self.weak.clone();
            tabs = tabs.child(
                self.hit(format!("tab-{i}"), title, move |s, w, cx| {
                    s.desk.group = i;
                    s.set(Field::PaletteQuery, "", w, cx);
                    s.focus_palette(w, cx)
                })
                .justify_center()
                .size(px(if self.width < 380. { 29. } else { 33. }))
                .text_size(px(19.))
                .child(key)
                .when(active, |d| selected_button(d, p))
                .on_hover(emoji_hover(weak, key, title)),
            )
        }
        let entries = self.emoji_results(&q, cx);
        let width = (self.width - 42.).min(360.);
        let columns = if width < 338. { 7 } else { 8 };
        let mut grid = col().gap_1();
        for chunk in entries.chunks(columns) {
            grid = grid.child(row().flex_none().children(chunk.iter().map(|&(value, title)| {
                let id = msg.cloned();
                let weak = self.weak.clone();
                self.hit(format!("emoji-{value}"), title, move |s, w, cx| {
                    s.use_emoji(value, id.as_ref(), w, cx)
                })
                .size(px(width / columns as f32))
                .justify_center()
                .text_size(px(24.))
                .child(value)
                .on_hover(emoji_hover(weak, value, title))
            })))
        }
        if entries.is_empty() {
            grid = grid.child(self.hint(t.none).p_4())
        }
        let tones = ["👋", "👋🏻", "👋🏼", "👋🏽", "👋🏾", "👋🏿"];
        let mut d = col().gap_2().child(
            row().gap_2().child(fill().child(self.field(Field::PaletteQuery, "search", ""))).child(
                self.hit("tone", t.tone, |s, w, cx| {
                    s.desk.tone_open = !s.desk.tone_open;
                    s.focus_palette(w, cx)
                })
                .gap_1()
                .px_2()
                .h(px(44.))
                .text_size(px(21.))
                .child(tones[self.desk.tone])
                .child(icon("chevron-down", 14., p.sub)),
            ),
        );
        if self.desk.tone_open {
            d = d.child(row().justify_center().gap_2().p_1().bg(rgb(p.soft)).rounded(px(10.)).children(
                tones.into_iter().enumerate().map(|(i, key)| {
                    self.hit(format!("tone-{i}"), t.tone, move |s, w, cx| {
                        s.desk.tone = i;
                        s.desk.tone_open = false;
                        s.focus_palette(w, cx);
                        s.save_preference("tone", &i.to_string())
                    })
                    .size(px(36.))
                    .text_size(px(20.))
                    .justify_center()
                    .child(key)
                    .when(i == self.desk.tone, |d| selected_button(d, p))
                }),
            ))
        } else {
            d = d.child(tabs)
        }
        d.child(row().justify_between().child(bold(name, 13., p.sub).ml_2()).when(
            msg.is_none() && !matches!(self.compose, Compose::Edit(..)),
            |d| {
                d.when_some(self.chat.as_ref(), |d, room| {
                    d.child(
                        self.hit("open-stickers", t.stickers, show(Dialog::Stickers(room.clone())))
                            .gap_1()
                            .px_2()
                            .h(px(28.))
                            .child(img("small/stickers/love.png").size(px(21.)))
                            .child(bold(t.stickers, 13., p.accent)),
                    )
                })
            },
        ))
        .child(
            div()
                .id(format!("glyphs-{}-{q}", self.desk.group))
                .overflow_y_scroll()
                .h(px((self.height - 325.).clamp(112., 236.)))
                .child(grid),
        )
        .child(line(p.line))
        .child(
            row()
                .px_2()
                .gap_2()
                .h(px(30.))
                .when_some(self.desk.emoji_hover.or_else(|| entries.first().copied()), |d, (key, title)| {
                    d.child(label(key, 21., p.fg)).child(bold(title, 14., p.sub).truncate())
                }),
        )
    }
    pub(super) fn expand_shortcode(&mut self, w: &mut Window, cx: &mut Cx) {
        let state = self.composer.read(cx);
        let end = state.cursor();
        let value = state.value();
        let Some(token) = value
            .get(..end)
            .and_then(|v| v.split_whitespace().next_back())
            .filter(|s| s.len() > 2 && s.starts_with(':') && s.ends_with(':') && value[..end].ends_with(s))
        else {
            return;
        };
        let q = fold(&token[1..token.len() - 1]);
        if let Some(e) = catalog().iter().find(|e| rank(e, &q) == 0 && self.supported(e.glyph, cx)) {
            let key = e.value(self.desk.tone);
            self.composer.update(cx, |s, cx| {
                s.set_selected_range(end - token.len()..end, cx);
                s.replace(key.to_owned(), w, cx)
            });
            self.remember(key)
        }
    }
    fn suggestions(&self, cx: &App) -> Option<(usize, Vec<Suggestion>)> {
        if !self.composer_focused || !self.chat_visible() || self.desk.suggestion == usize::MAX {
            return None;
        }
        let state = self.composer.read(cx);
        let text = state.value();
        let prefix = text.get(..state.cursor())?;
        let token = prefix.split_whitespace().next_back()?;
        if !prefix.ends_with(token) {
            return None;
        }
        if token.starts_with('/') && token == text.as_str() {
            let prefix = fold(token);
            let list: Vec<_> = shortcuts::choices(&prefix)
                .filter(|item| self.offers(*item))
                .map(|item| Suggestion {
                    value: item.name(self.lang, &prefix).into(),
                    label: item.label(self.t).into(),
                    choice: Choice::Shortcut(item),
                })
                .collect();
            return (!list.is_empty()).then_some((0, list));
        }
        if !token.starts_with(['@', ':']) {
            return None;
        }
        let q = fold(token.get(1..)?);
        let mut list = Vec::new();
        if token.starts_with('@') {
            let everyone = self.t.mention_room;
            if self.current()?.permissions.mention_everyone && !q.is_empty() && everyone.contains(&q) {
                list.push(Suggestion {
                    value: everyone.into(),
                    label: self.t.everyone.into(),
                    choice: Choice::Everyone,
                })
            }
            if let Some(members) = &self.members {
                for m in members
                    .iter()
                    .filter(|m| {
                        m.state == MemberState::Joined
                            && (fold(&m.person.name).contains(&q) || m.person.id.as_str().contains(&q))
                    })
                    .take(5)
                {
                    list.push(Suggestion {
                        value: format!("@{}", m.person.name).into(),
                        label: m.person.id.to_string().into(),
                        choice: Choice::Member(m.person.clone()),
                    })
                }
            }
        } else if token.starts_with(':') && !q.is_empty() {
            for e in ranked(&q).filter(|e| self.supported(e.glyph, cx)).take(5) {
                list.push(Suggestion {
                    value: e.value(self.desk.tone).into(),
                    label: e.label(self.lang).into(),
                    choice: Choice::Emoji,
                })
            }
        }
        (!list.is_empty()).then_some((prefix.len() - token.len(), list))
    }
    fn insert_suggestion(&mut self, start: usize, item: &Suggestion, w: &mut Window, cx: &mut Cx) {
        match &item.choice {
            Choice::Member(v) => {
                self.desk.tagged.retain(|p| p.name != v.name);
                self.desk.tagged.push(v.clone())
            }
            Choice::Emoji => self.remember(&item.value),
            Choice::Everyone => {}
            Choice::Shortcut(cmd) => {
                // A delayed click must not clear a new draft.
                let value = self.composer.read(cx).value();
                if value.starts_with('/') && shortcuts::choices(&fold(&value)).any(|c| c == *cmd) {
                    self.use_shortcut(*cmd, w, cx);
                }
                return;
            }
        }
        self.composer.update(cx, |i, cx| {
            i.focus(w, cx);
            i.set_selected_range(start..i.cursor(), cx);
            i.replace(format!("{} ", item.value), w, cx)
        })
    }
    pub(super) fn suggestion_key(&mut self, key: &str, w: &mut Window, cx: &mut Cx) -> bool {
        if key == "enter" && matches!(self.dialog, Some(Dialog::Emoji | Dialog::React(_))) {
            let q = fold(self.value(Field::PaletteQuery, cx).trim());
            if let Some(&(key, _)) = self.emoji_results(&q, cx).first() {
                let id = if let Some(Dialog::React(id)) = &self.dialog { Some(id.clone()) } else { None };
                self.use_emoji(key, id.as_ref(), w, cx)
            }
            return true;
        }
        if matches!(self.dialog, Some(Dialog::Jump | Dialog::Forward(_) | Dialog::ShareContact(_)))
            && matches!(key, "up" | "down")
        {
            let n = self.jump_rooms(cx).len().max(1);
            self.desk.destination = (self.desk.destination + if key == "up" { n - 1 } else { 1 }) % n;
            return true;
        }
        let Some((start, list)) = self.suggestions(cx) else { return false };
        let n = list.len();
        let i = self.desk.suggestion % n;
        match key {
            "up" => self.desk.suggestion = (i + n - 1) % n,
            "down" => self.desk.suggestion = (i + 1) % n,
            "escape" => self.desk.suggestion = usize::MAX,
            "enter" | "tab" => self.insert_suggestion(start, &list[i], w, cx),
            _ => return false,
        }
        if matches!(key, "up" | "down") {
            self.desk.suggestion_scroll.scroll_to_item(self.desk.suggestion);
        }
        true
    }
    pub(super) fn suggestion_view(&self, cx: &App) -> Option<Div> {
        let (start, list) = self.suggestions(cx)?;
        let selected = self.desk.suggestion % list.len();
        let p = self.p;
        let rows = col()
            .id("composer-suggestions")
            .overflow_y_scroll()
            .track_scroll(&self.desk.suggestion_scroll)
            .max_h(px((self.height * 0.32).clamp(78., 234.)))
            .children(list.into_iter().enumerate().map(|(i, item)| {
                let value = item.value.clone();
                let name = item.label.clone();
                let face = match &item.choice {
                    Choice::Member(person) => Some(self.face(person, 28.)),
                    _ => None,
                };
                let shortcut = matches!(item.choice, Choice::Shortcut(_));
                self.hit(format!("suggest-{i}"), name.clone(), move |s, w, cx| {
                    s.insert_suggestion(start, &item, w, cx)
                })
                .px_3()
                .h(px(39.))
                .flex_none()
                .gap_2()
                .when(i == selected, |d| selected_button(d, p))
                .children(face)
                .child(
                    bold(value, 16., if shortcut { p.accent } else { p.fg })
                        .truncate()
                        .when(shortcut, |d| d.flex_none()),
                )
                .child(self.hint(name).min_w_0().truncate())
            }));
        Some(col().rounded(px(14.)).bg(rgb(p.panel)).p_2().child(rows))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_faces_have_readable_names() {
        assert_eq!(display_faces("🫩 🫫", Language::PT_BR), "(rosto com olheiras) (rosto rachando)");
        assert_eq!(display_faces("🫫 😄", Language::EN), "(cracking face) 😄");
        assert!(!missing_face("🤗"));
    }
    #[test]
    fn search_both_languages() {
        assert!(catalog().len() > 1800);
        assert!(catalog().iter().any(|e| e.tags.contains(&fold("Coração")) && e.tags.contains("heart")));
        assert!(catalog().iter().all(|e| !e.pt.is_empty() && !e.en.is_empty()));
    }
    #[test]
    fn search_prioritizes_shortcuts_and_names() {
        for (q, glyph) in [("cora", "❤️"), ("coracao", "❤️"), ("tad", "🎉"), ("tada", "🎉")] {
            assert_eq!(ranked(q).next().map(|e| e.glyph), Some(glyph), "{q}");
        }
    }
    #[test]
    fn mentions_only_whole_names() {
        assert!(!has_tag("a@ana @anabela", "@ana"));
        assert!(has_tag("@Ana Maria!", "@Ana Maria"))
    }
}
