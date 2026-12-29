use super::*;
use ruma_common::{MatrixToUri, MatrixUri, matrix_uri::MatrixId};

pub(super) fn share_profile(user: &UserId) -> Option<String> {
    let id = <&ruma_common::UserId>::try_from(user.as_str()).ok()?;
    Some(id.matrix_to_uri().to_string())
}

/// Only promote a standalone permalink. Keep plain IDs, mentions and
/// messages with additional text in their original selectable form.
pub(super) fn contact_card(input: &str) -> Option<UserId> {
    let input = input.trim();
    if !input.starts_with("https://matrix.to/#/") && !input.starts_with("matrix:") {
        return None;
    }
    profile_id(input)
}

pub(super) fn profile_id(input: &str) -> Option<UserId> {
    let input = input.trim();
    if input.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    if input.starts_with('@') {
        return <&ruma_common::UserId>::try_from(input).ok().map(|id| UserId::new(id.as_str()));
    }
    let link = matrix_link(input)?;
    let MatrixId::User(user) = link.id() else { return None };
    if user.as_str().chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    Some(UserId::new(user.as_str()))
}

/// Resolve a profile link locally. Never send arbitrary URLs and their query
/// strings to the provider's user directory.
pub(super) fn person_query(input: Arc<str>) -> Option<Arc<str>> {
    if input.is_empty() {
        return None;
    }
    if input.contains("://") || input.starts_with("matrix:") {
        return profile_id(&input).map(|user| user.as_str().into());
    }
    Some(input)
}

/// Parse Matrix links locally, including the legacy HTTP form, without
/// contacting a redirector. Keep the original routing hints for joining.
fn matrix_link(input: &str) -> Option<MatrixToUri> {
    if input.is_empty() || input.len() > 8192 || input.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    // Ruma can treat a malformed escape as a literal percent sign.
    if input
        .split('%')
        .skip(1)
        .any(|s| !s.as_bytes().get(..2).is_some_and(|digits| digits.iter().all(u8::is_ascii_hexdigit)))
    {
        return None;
    }
    if input.starts_with("matrix:") {
        return MatrixUri::parse(input).ok().map(MatrixToUri::from);
    }
    if let Some(rest) = input.strip_prefix("http://matrix.to/#/") {
        return MatrixToUri::parse(&format!("https://matrix.to/#/{rest}")).ok();
    }
    MatrixToUri::parse(input).ok()
}

enum Address {
    Id(RoomId),
    Alias(ruma_common::OwnedRoomAliasId),
}

pub(super) struct RoomLink {
    address: Address,
    pub event: Option<EventId>,
}

impl RoomLink {
    pub(super) fn name<'a>(&'a self, app: &'a Salve) -> &'a str {
        match &self.address {
            Address::Id(id) if app.room(id).is_some() || app.space(id).is_some() => app.name(id),
            Address::Id(id) => id.as_str(),
            Address::Alias(alias) => alias.as_str(),
        }
    }
}

pub(super) fn room_link(input: &str) -> Option<RoomLink> {
    let link = matrix_link(input.trim())?;
    let (id, event) = match link.id() {
        MatrixId::Room(id) => (id.as_str(), None),
        MatrixId::RoomAlias(alias) => (alias.as_str(), None),
        MatrixId::Event(room, event) => (room.as_str(), Some(event.as_str())),
        _ => return None,
    };
    if [Some(id), event]
        .into_iter()
        .flatten()
        .any(|part| part.len() <= 1 || part.chars().any(|c| c.is_control() || c.is_whitespace()))
    {
        return None;
    }
    let address = if id.starts_with('!') {
        Address::Id(RoomId::new(id))
    } else {
        Address::Alias(ruma_common::OwnedRoomAliasId::try_from(id).ok()?)
    };
    Some(RoomLink { address, event: event.map(EventId::new) })
}

/// A Web invitation may address a room or alias, never a user or a message.
pub(super) fn invite(url: &str) -> Option<RoomLink> {
    url.strip_prefix("https://matrix.to/#/")?;
    room_link(url).filter(|link| link.event.is_none())
}

pub(super) fn web_invite(client: &str, url: &str) -> Option<Arc<str>> {
    invite(url)?;
    let fragment = url.strip_prefix("https://matrix.to/")?;
    Some(format!("{client}{fragment}").into())
}

/// Open our own invitations in this session instead of starting a second
/// browser tab. Only rewrite the exact base used to create the link.
pub(super) fn resolve_room(client: Option<&str>, url: &str) -> Option<(RoomLink, Option<String>)> {
    if let Some(fragment) = client.and_then(|base| url.trim().strip_prefix(base))
        && fragment.starts_with("#/")
        && fragment.len() <= 8192
    {
        let matrix = format!("https://matrix.to/{fragment}");
        return Some((invite(&matrix)?, Some(matrix)));
    }
    Some((room_link(url)?, None))
}

#[derive(Default)]
pub(super) enum ShareSheet {
    #[default]
    Idle,
    Open(Rc<()>),
    Unavailable,
}

impl Salve {
    pub(super) fn share_link_button(&self, link: Arc<str>) -> Button {
        self.btn("external-link", self.t.share_via, move |s, _, cx| {
            if matches!(s.form.link_share, ShareSheet::Open(_)) {
                return;
            }
            let request = Rc::new(());
            s.form.link_share = ShareSheet::Open(Rc::clone(&request));
            let result = s.platform.try_share_link(&link);
            cx.spawn(async move |this, cx| {
                let opened = result.await;
                let _ = this.update(cx, |s, cx| {
                    if matches!(&s.form.link_share, ShareSheet::Open(active) if Rc::ptr_eq(active, &request))
                    {
                        s.form.link_share = if opened { ShareSheet::Idle } else { ShareSheet::Unavailable };
                        cx.notify();
                    }
                });
            })
            .detach();
        })
    }

    pub(super) fn share_link_hint(&self) -> Option<Div> {
        matches!(self.form.link_share, ShareSheet::Unavailable).then(|| self.hint(self.t.share_link_failed))
    }

    pub(super) fn visit_link(&mut self, url: &str, w: &mut Window, cx: &mut Cx) -> bool {
        if let Some(id) = profile_id(url) {
            self.show(Dialog::Person(self.contact_person(&id), None), w, cx);
            return true;
        }
        let Some((link, converted)) = resolve_room(self.web_client.as_deref(), url) else { return false };
        if let Address::Id(id) = &link.address {
            if self.space(id).is_some_and(|space| space.membership == Membership::Joined) {
                self.close(w, cx);
                self.choose_space(id.clone(), w, cx);
                return true;
            }
            if self.room(id).is_some_and(|r| r.membership == Membership::Joined) {
                self.choose_destination(id.clone(), w, cx);
                if let Some(event) = link.event {
                    self.jump(event);
                }
                return true;
            }
        }
        // The community form has its own explicit Join button.
        if matches!(self.dialog, Some(Dialog::Community)) {
            let Some(matrix) = converted else { return false };
            self.submit_form(Command::JoinByAddress(matrix.into()), w, cx);
            return true;
        }
        self.confirm_room_link(&link, converted.as_deref().unwrap_or(url), w, cx);
        true
    }

    pub(super) fn confirm_room_link(&mut self, link: &RoomLink, url: &str, w: &mut Window, cx: &mut Cx) {
        self.show(
            Dialog::Confirm {
                title: self.t.join_link_title.to_string(),
                detail: self.t.join_link_info.replace("{}", link.name(self)),
                action: Command::JoinByAddress(url.trim().into()),
            },
            w,
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn message_link(input: &str) -> Option<(RoomId, EventId)> {
        let link = room_link(input)?;
        let Address::Id(room) = link.address else { return None };
        Some((room, link.event?))
    }

    #[test]
    fn links_to_spaces_aliases_and_events_remain_distinct() {
        let community = room_link("https://matrix.to/#/%21rooftop%3Atest?via=test").unwrap();
        assert!(matches!(community.address, Address::Id(id) if id.as_str() == "!rooftop:test"));
        assert!(community.event.is_none());
        let room = room_link("https://matrix.to/#/%23musica%3Atest").unwrap();
        assert!(matches!(room.address, Address::Alias(alias) if alias.as_str() == "#musica:test"));
        assert!(room_link("https://matrix.to.evil/#/!x:test").is_none());
        assert!(room_link("https://matrix.to/#/@x:test").is_none());
        assert!(room_link("matrix:roomid/foo:test?via=test").is_some());
    }

    #[test]
    fn only_room_links_are_shareable_as_web_invitations() {
        let base = "https://example.org/salve/web/";
        let url = "https://matrix.to/#/%23rooftop%3Atest?via=test";
        assert_eq!(
            web_invite(base, url).as_deref(),
            Some("https://example.org/salve/web/#/%23rooftop%3Atest?via=test")
        );
        let web = web_invite(base, url).unwrap();
        assert_eq!(resolve_room(Some(base), &web).unwrap().1.as_deref(), Some(url));
        assert!(resolve_room(Some("https://example.org/"), &web).is_none());
        assert!(resolve_room(None, &web).is_none());
        assert!(resolve_room(Some(base), "https://example.org/salve/web/#/@x:test").is_none());
        assert!(resolve_room(Some(base), url).unwrap().1.is_none());
        for url in [
            "https://matrix.to/#/!room:test/$event",
            "https://matrix.to/#/@someone:test",
            "https://matrix.to/#/%0A!room",
            "https://matrix.to.invalid/#/!room",
            "https://matrix.to/#/!room%0d",
            "matrix:roomid/rooftop:test",
        ] {
            assert!(web_invite(base, url).is_none());
        }
    }

    #[test]
    fn profiles_are_validated_and_arbitrary_urls_never_become_directory_queries() {
        let user = UserId::new("@bia:example.org:8448");
        let link = share_profile(&user).unwrap();
        for value in [
            &link[..],
            user.as_str(),
            "matrix:u/bia:example.org:8448?action=chat",
            "https://matrix.to/#/%40bia%3Aexample.org%3A8448",
        ] {
            assert_eq!(profile_id(value), Some(user.clone()));
            assert_eq!(person_query(value.into()).as_deref(), Some(user.as_str()));
        }
        for value in [
            "https://matrix.to.evil/#/@bia:example.org",
            "https://example.org?token=private",
            "matrix:roomid/x:test",
            "https://matrix.to/#/!room:test/$event",
            "https://matrix.to/#/@b%0Aa:example.org",
            "https://matrix.to/#/@bia:example.org trailing",
        ] {
            assert!(profile_id(value).is_none());
            assert!(person_query(value.into()).is_none());
        }
        assert_eq!(person_query("Bia".into()).as_deref(), Some("Bia"));
        assert!(profile_id("@bia").is_none());
    }

    #[test]
    fn cards_preserve_other_text_and_do_not_turn_mentions_into_profile_links() {
        let user = UserId::new("@bia:example.org");
        let link = share_profile(&user).unwrap();
        assert_eq!(contact_card(&link).as_ref(), Some(&user));
        assert_eq!(contact_card("matrix:u/bia:example.org").as_ref(), Some(&user));
        for text in [
            user.as_str(),
            &format!("See {link}"),
            &format!("{link}\nhttps://example.org"),
            "https://matrix.to/#/!rooftop:example.org",
            "https://matrix.to/#/@bad%0A:example.org",
            "https://matrix.to.invalid/#/@bia:example.org",
            "[Bia](https://matrix.to/#/@other:example.org)",
        ] {
            assert_eq!(contact_card(text), None, "{text}");
        }
    }

    #[test]
    fn matrix_permalinks() {
        for url in [
            "https://matrix.to/#/!coffee:test/$cake",
            "https://matrix.to/#/%21coffee%3Atest/%24cake?via=test",
            "matrix:roomid/coffee:test/e/cake",
        ] {
            assert_eq!(message_link(url), Some((RoomId::new("!coffee:test"), EventId::new("$cake"))))
        }
        for url in [
            "https://matrix.to.evil/#/!x/$y",
            "https://matrix.to/#/!x",
            "https://matrix.to/#/!x/$y%0A",
            "https://matrix.to/#/!x/$y?via=test comentário",
            "https://matrix.to/#/!x/$%xy",
            "https://matrix.to/#/@x:test/$y",
        ] {
            assert_eq!(message_link(url), None)
        }
    }
}
