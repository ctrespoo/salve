//! Composer shortcuts open the same dialogs as the chat toolbar. Keep
//! parsing in the UI so an API caller sending a literal slash stays literal.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shortcut {
    Poll,
    Action,
    Nick,
    Sticker,
    Contact,
    Location,
    Date,
    Search,
    Threads,
    Saved,
    Media,
    Pins,
    Invite,
    Alerts,
}

impl Shortcut {
    const ALL: [Self; 14] = [
        Self::Poll,
        Self::Action,
        Self::Nick,
        Self::Sticker,
        Self::Contact,
        Self::Location,
        Self::Date,
        Self::Search,
        Self::Threads,
        Self::Saved,
        Self::Media,
        Self::Pins,
        Self::Invite,
        Self::Alerts,
    ];

    fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::Action => ("/me", "/eu"),
            Self::Poll => ("/poll", "/enquete"),
            Self::Sticker => ("/sticker", "/figurinha"),
            Self::Contact => ("/contact", "/contato"),
            Self::Location => ("/location", "/local"),
            Self::Nick => ("/nick", "/apelido"),
            Self::Invite => ("/invite", "/convidar"),
            Self::Search => ("/search", "/buscar"),
            Self::Date => ("/date", "/data"),
            Self::Threads => ("/threads", "/topicos"),
            Self::Saved => ("/saved", "/salvas"),
            Self::Media => ("/media", "/midia"),
            Self::Pins => ("/pins", "/fixadas"),
            Self::Alerts => ("/alerts", "/avisos"),
        }
    }

    fn exact(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|item| {
            let (en, pt) = item.names();
            en == key || pt == key
        })
    }

    pub(super) fn name(self, lang: Language, prefix: &str) -> &'static str {
        let (en, pt) = self.names();
        if pt.starts_with(prefix) && (lang == Language::PT_BR || !en.starts_with(prefix)) { pt } else { en }
    }

    pub(super) fn label(self, t: &Texts) -> &'static str {
        match self {
            Self::Poll => t.make_poll,
            Self::Action => t.emote_help,
            Self::Sticker => t.sticker_send,
            Self::Contact => t.share_contact,
            Self::Location => t.share_location,
            Self::Nick => t.room_nickname,
            Self::Invite => t.invite_people,
            Self::Search => t.find_messages,
            Self::Date => t.jump_date,
            Self::Threads => t.threads,
            Self::Saved => t.bookmarks,
            Self::Media => t.shared_content,
            Self::Pins => t.pins,
            Self::Alerts => t.notifications,
        }
    }

    fn available(self, room: &Room, composing: &Compose) -> bool {
        if !room.permissions.send || matches!(composing, Compose::Edit(..)) {
            return false;
        }
        if !matches!(composing, Compose::New) {
            return self == Self::Action;
        }
        match self {
            Self::Nick => room.can_set_nickname(),
            Self::Invite => {
                matches!(
                    room.kind,
                    RoomKind::Group | RoomKind::Text | RoomKind::Voice | RoomKind::Announcements
                ) && room.permissions.invite
            }
            Self::Threads => matches!(room.kind, RoomKind::Group | RoomKind::Text | RoomKind::Announcements),
            Self::Poll
            | Self::Action
            | Self::Contact
            | Self::Location
            | Self::Date
            | Self::Sticker
            | Self::Search
            | Self::Saved
            | Self::Media
            | Self::Pins
            | Self::Alerts => true,
        }
    }
}

pub(super) fn choices(prefix: &str) -> impl Iterator<Item = Shortcut> + '_ {
    Shortcut::ALL.into_iter().filter(move |item| {
        let (en, pt) = item.names();
        en.starts_with(prefix) || pt.starts_with(prefix)
    })
}

pub(super) enum Line<'a> {
    Text(&'a str),
    Action(&'a str),
}

/// Only the action command takes an argument. A doubled slash escapes a
/// recognized name without rewriting paths, URLs or other people's commands.
pub(super) fn outgoing(text: &str) -> Line<'_> {
    let Some(rest) = text.strip_prefix('/') else { return Line::Text(text) };
    if rest.starts_with('/') && rest.split_whitespace().next().and_then(Shortcut::exact).is_some() {
        return Line::Text(rest);
    }
    if let Some((key, action)) = text.split_once(' ')
        && Shortcut::exact(key) == Some(Shortcut::Action)
        && !action.trim().is_empty()
    {
        return Line::Action(action.trim());
    }
    Line::Text(text)
}

impl Salve {
    pub(super) fn offers(&self, item: Shortcut) -> bool {
        self.attachment.is_none()
            && self.recorder.is_none()
            && self.current().is_some_and(|room| item.available(room, &self.compose))
    }

    /// The send button and keyboard should open the same action for a full name.
    pub(super) fn exact_shortcut(&self, text: &str) -> Option<Shortcut> {
        if self.desk.suggestion == usize::MAX || !text.starts_with('/') {
            return None;
        }
        Shortcut::exact(text.trim_end()).filter(|item| self.offers(*item))
    }

    pub(super) fn use_shortcut(&mut self, item: Shortcut, w: &mut Window, cx: &mut Cx) {
        let Some(room) = self.chat.clone() else { return };
        if !self.offers(item) || !self.chat_visible() {
            return;
        }
        self.stop_typing();
        if item != Shortcut::Action {
            self.set_draft_text("", w, cx);
            self.draft_changed();
            self.flush_draft(cx);
        }
        match item {
            Shortcut::Action => {
                self.set_draft_text(&format!("{} ", item.name(self.lang, "/")), w, cx);
                self.composer.update(cx, |input, cx| input.focus(w, cx));
            }
            Shortcut::Poll => self.show(Dialog::NewPoll(room), w, cx),
            Shortcut::Contact => self.show(Dialog::ChooseContact(room), w, cx),
            Shortcut::Location => self.show(Dialog::Location(room), w, cx),
            Shortcut::Sticker => self.show(Dialog::Stickers(room), w, cx),
            Shortcut::Invite => self.show(Dialog::Invite(room), w, cx),
            Shortcut::Nick | Shortcut::Alerts => {
                self.show(Dialog::Settings(room), w, cx);
                if item == Shortcut::Nick {
                    self.form.settings = manage::Section::Nickname;
                    self.focus_field(Field::Nickname, w, cx);
                } else {
                    self.form.settings = manage::Section::Alerts;
                }
            }
            Shortcut::Search => self.toggle_pane(Pane::Search, w, cx),
            Shortcut::Date => self.show_calendar(w, cx),
            Shortcut::Media => self.toggle_pane(Pane::Shared(SharedFilter::PhotosAndVideos), w, cx),
            Shortcut::Threads => self.toggle_pane(Pane::Threads, w, cx),
            Shortcut::Saved => self.toggle_pane(Pane::Bookmarks, w, cx),
            Shortcut::Pins => self.toggle_pane(Pane::Pins, w, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_languages_resolve_to_the_same_command_without_duplicates() {
        for shortcut in Shortcut::ALL {
            let (en, pt) = shortcut.names();
            for name in [en, pt] {
                assert_eq!(Shortcut::exact(name), Some(shortcut));
                assert_eq!(choices(name).next(), Some(shortcut));
            }
            assert_eq!(shortcut.name(Language::PT_BR, "/"), pt);
            assert_eq!(shortcut.name(Language::EN, "/"), en);
        }
        assert_eq!(choices("/").count(), Shortcut::ALL.len());
    }

    #[test]
    fn emotes_need_a_body_and_never_rewrite_paths() {
        assert!(matches!(outgoing("/eu  sorri"), Line::Action("sorri")));
        assert!(matches!(outgoing("/me waves"), Line::Action("waves")));
        assert!(matches!(outgoing("//me waves"), Line::Text("/me waves")));
        for input in ["/me", "/me ", "say /me waves", "/media/music", "//server/shared", "/europa"] {
            assert!(matches!(outgoing(input), Line::Text(text) if text == input));
        }
    }
}
