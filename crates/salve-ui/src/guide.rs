//! Local help is available before sign-in, including during a provider outage.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Topic {
    Account,
    Chats,
    Community,
    Privacy,
}

impl Salve {
    pub(super) fn open_guide(&mut self, w: &mut Window, cx: &mut Cx) {
        let page = if self.account().is_none() {
            Topic::Account
        } else if self.community.is_some() {
            Topic::Community
        } else {
            Topic::Chats
        };
        self.show(Dialog::Guide(page), w, cx);
    }

    pub(super) fn guide(&self, page: Topic) -> Div {
        let t = self.t;
        let (art, tips) = match page {
            Topic::Account => (
                ProfileCover::Rooftops,
                [("globe", t.guide_provider), ("user-plus", t.guide_register), ("server", t.guide_signin)],
            ),
            Topic::Chats => (
                ProfileCover::Ocean,
                [("square-pen", t.guide_contact), ("mic", t.guide_voice), ("check-check", t.guide_checks)],
            ),
            Topic::Community => (
                ProfileCover::Festival,
                [("users", t.guide_invite), ("hash", t.guide_channels), ("monitor-play", t.guide_screen)],
            ),
            Topic::Privacy => (
                ProfileCover::Forest,
                [("lock-keyhole", t.guide_lock), ("key-round", t.guide_security), ("bell", t.guide_alerts)],
            ),
        };
        let topics = [
            (Topic::Account, t.account),
            (Topic::Chats, t.chats),
            (Topic::Community, t.community),
            (Topic::Privacy, t.privacy),
        ];
        let columns = if self.width < 490. { 2 } else { 4 };
        let body = col()
            .gap_4()
            .child(col().gap_1().children(topics.chunks(columns).map(|section| {
                row().gap_1().children(section.iter().copied().map(|(topic, name)| {
                    self.choice(name, page == topic, move |s, _, _| {
                        s.dialog = Some(Dialog::Guide(topic));
                    })
                    .flex_1()
                    .min_w_0()
                    .whitespace_normal()
                    .text_center()
                }))
            })))
            .when(self.height >= 620., |d| {
                d.child(profile::banner(art, "", if self.small() { 70. } else { 104. }))
            })
            .children(tips.into_iter().map(|(name, tip)| {
                row()
                    .items_start()
                    .gap_3()
                    .child(
                        center().size(px(34.)).flex_none().rounded(px(10.)).bg(rgb(self.p.tint)).child(icon(
                            name,
                            18.,
                            self.p.accent,
                        )),
                    )
                    .child(label(tip, 15., self.p.fg).flex_1().min_w_0().whitespace_normal())
            }));
        let signed_in = self.account().is_some();
        let action = if signed_in {
            match page {
                Topic::Account => t.profile,
                Topic::Chats => t.new_chat,
                Topic::Community => t.community,
                Topic::Privacy => t.security,
            }
        } else {
            t.back
        };
        body.child(
            self.primary(if signed_in { "arrow-right" } else { "arrow-left" }, action, move |s, w, cx| {
                s.close(w, cx);
                if signed_in && s.account().is_some() {
                    match page {
                        Topic::Account => s.page(Page::Settings(Tab::Profile), w, cx),
                        Topic::Chats => s.show(Dialog::NewChat, w, cx),
                        Topic::Community => s.show(Dialog::Community, w, cx),
                        Topic::Privacy => s.page(Page::Settings(Tab::Security), w, cx),
                    }
                }
            })
            .self_end(),
        )
    }
}
