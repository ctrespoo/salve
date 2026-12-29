//! Optional, session-scoped extensions. Never send a plaintext fallback.
#[cfg(test)]
mod tests;
mod transport;
mod windows;

use crate::{
    actor::Ctx,
    error::Result,
    manage::{parse_room, parse_user},
    session::Session,
};
use futures_util::{FutureExt, select_biased};
use matrix_sdk::{
    ruma::{
        OwnedUserId, RoomId, UserId,
        events::room::{join_rules::JoinRule, member::MembershipState},
    },
    sleep::sleep,
    timeout::timeout,
};
use salve_api::{
    Availability, ContactSignal, Event, FailureKind, Outcome, Presence, SocialSharing, SocialTarget,
};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashMap},
    rc::Rc,
    sync::Arc,
    time::Duration,
};
use tokio::sync::watch;
use transport::{Endpoint, Incoming, Kind, Packet, WINDOW};
use windows::{Book, MAX_FOCUS, Now, Peer};

pub(crate) struct Social {
    settings: Cell<SocialSharing>,
    invalidated: Cell<SocialSharing>,
    foreground: Cell<bool>,
    mode: Cell<Availability>,
    contacts: RefCell<BTreeSet<OwnedUserId>>,
    revoked: RefCell<BTreeSet<OwnedUserId>>,
    focus: RefCell<Rc<[Peer]>>,
    cards: RefCell<Vec<Peer>>,
    native: RefCell<HashMap<OwnedUserId, (Presence, i64)>>,
    change: watch::Sender<()>,
    refresh: watch::Sender<()>,
    start: web_time::Instant,
}

impl Social {
    pub fn new(settings: SocialSharing, mode: Availability) -> Self {
        Self {
            settings: Cell::new(settings),
            invalidated: Cell::default(),
            mode: Cell::new(mode),
            foreground: Cell::new(false),
            contacts: Default::default(),
            revoked: Default::default(),
            focus: Default::default(),
            cards: Default::default(),
            native: Default::default(),
            change: watch::channel(()).0,
            refresh: watch::channel(()).0,
            start: web_time::Instant::now(),
        }
    }

    fn now(&self) -> Now {
        Now { wall: crate::rooms::now_ms(), tick: self.start.elapsed().as_millis() as i64 }
    }

    pub fn configure(&self, settings: SocialSharing) {
        if settings == SocialSharing::default() {
            self.foreground.set(false);
            self.focus.take();
            self.cards.borrow_mut().clear();
        }
        if !settings.presence {
            self.native.borrow_mut().clear();
        }
        let reset = self.invalidated.get();
        self.invalidated.set(SocialSharing {
            presence: reset.presence || !settings.presence,
            profile: reset.profile || !settings.profile,
        });
        self.settings.set(settings);
        self.wake();
    }

    pub fn contacts(&self, users: &BTreeSet<OwnedUserId>) {
        if *self.contacts.borrow() != *users {
            let next = users.iter().take(crate::contacts::CAPACITY).cloned().collect();
            self.revoke(self.contacts.borrow().difference(&next));
            self.contacts.replace(next);
            self.wake();
        }
    }

    // Removing and re-adding a peer can happen before the actor gets another
    // turn. Its old subscription must not become valid again in the meantime.
    pub fn revoke<'a>(&self, users: impl Iterator<Item = &'a OwnedUserId>) {
        if self.settings.get() == SocialSharing::default() {
            return;
        }
        let mut revoked = self.revoked.borrow_mut();
        for user in users {
            if revoked.len() >= crate::contacts::CAPACITY {
                self.invalidate();
                break;
            }
            self.native.borrow_mut().remove(user);
            revoked.insert(user.clone());
        }
    }

    pub fn focus(&self, foreground: bool, targets: &[SocialTarget]) -> Result<Outcome> {
        let mut focus = Vec::new();
        let mut cards = Vec::new();
        if foreground {
            for target in targets.iter().take(MAX_FOCUS) {
                let user = parse_user(&target.user)?;
                if !focus.iter().any(|p: &Peer| p.user == user) {
                    let peer = Peer { user, room: parse_room(&target.room)? };
                    if target.card {
                        cards.push(peer.clone());
                    }
                    focus.push(peer);
                }
            }
        }
        if *self.cards.borrow() != cards {
            self.cards.replace(cards);
            self.refresh.send_replace(());
        }
        if foreground == self.foreground.get() && **self.focus.borrow() == focus {
            return Ok(Outcome::Done);
        }
        self.native.borrow_mut().retain(|user, _| focus.iter().any(|p| p.user == *user));
        self.focus.replace(focus.into());
        self.foreground.set(foreground);
        if !foreground {
            self.invalidate();
        }
        self.wake();
        Ok(Outcome::Done)
    }

    pub fn invalidate(&self) {
        self.native.borrow_mut().clear();
        self.invalidated.set(SocialSharing { presence: true, profile: true });
    }

    pub fn wake(&self) {
        self.change.send_replace(());
    }

    pub fn set_mode(&self, mode: Availability) {
        if mode == Availability::Invisible {
            self.invalidate();
        }
        self.mode.set(mode);
        self.wake();
    }

    fn observes_presence(&self) -> bool {
        self.settings.get().presence && self.mode.get() != Availability::Invisible
    }

    /// Check only the focused peers, even when the native poll covers two large lists.
    pub fn observe_focused(&self, mut lookup: impl FnMut(&UserId) -> Option<Presence>) {
        if self.observes_presence() {
            for peer in self.focus.borrow().iter() {
                if let Some(state) = lookup(&peer.user) {
                    self.remember(&peer.user, state);
                }
            }
        }
    }

    pub fn observe(&self, user: &UserId, state: Presence) {
        if self.observes_presence() && self.focus.borrow().iter().any(|peer| peer.user == user) {
            self.remember(user, state);
        }
    }

    fn remember(&self, user: &UserId, state: Presence) {
        if state == Presence::Unknown {
            return;
        }
        let mut native = self.native.borrow_mut();
        if let Some(previous) = native.get_mut(user) {
            if previous.0 == state && state != Presence::Offline {
                return;
            }
            *previous = (state, crate::rooms::now_ms());
        } else {
            native.insert(user.to_owned(), (state, crate::rooms::now_ms()));
        }
        self.refresh.send_replace(());
    }

    pub fn revalidate(&self, session: &Session) {
        if self.enabled(session) {
            self.refresh.send_replace(());
        }
    }

    /// Lazy-loaded members can arrive without changing the room summary.
    /// Wake only the open conversation, without cancelling a send in progress.
    pub fn members_loaded(&self, session: &Session, room: &RoomId) {
        if self.focus.borrow().iter().any(|peer| peer.room == room) {
            self.revalidate(session);
        }
    }

    fn enabled(&self, session: &Session) -> bool {
        self.foreground.get()
            && self.mode.get() != Availability::Invisible
            && self.settings.get() != SocialSharing::default()
            && session.online.get()
            && !session.closed.get()
    }

    fn permits(&self, kind: Kind) -> bool {
        kind.permitted(self.settings.get())
    }

    // The card can close while a store read is pending, without changing
    // the focused chat. Replies serve an existing request from the peer.
    fn interested(&self, peer: &Peer, kind: Kind) -> bool {
        self.permits(kind)
            && match kind {
                Kind::PresenceRequest => self.focus.borrow().contains(peer),
                Kind::ProfileRequest => self.cards.borrow().contains(peer),
                Kind::PresenceSnapshot | Kind::ProfileSnapshot => true,
            }
    }

    fn eligible(&self, session: &Session, peer: &Peer) -> bool {
        self.enabled(session)
            && self.contacts.borrow().contains(&peer.user)
            && session.client.get_room(&peer.room).is_some_and(|room| {
                room.joined_members_count() == 2
                    && matches!(room.join_rule(), Some(JoinRule::Invite))
                    && crate::delivery::partner(session, &room, &peer.user)
            })
    }

    async fn member(&self, session: &Session, peer: &Peer) -> bool {
        if !self.eligible(session, peer) {
            return false;
        }
        let Some(room) = session.client.get_room(&peer.room) else { return false };
        room.get_member_no_sync(&peer.user)
            .await
            .ok()
            .flatten()
            .is_some_and(|m| *m.membership() == MembershipState::Join)
            && self.eligible(session, peer)
    }
}

pub(crate) fn watch(ctx: &Ctx, session: &Rc<Session>) {
    session.emit(Event::SocialSharing(session.social.settings.get()));
    let mut changes = session.social.change.subscribe();
    let mut refresh = session.social.refresh.subscribe();
    let (gate, enabled) = watch::channel(SocialSharing::default());
    let mut incoming = transport::listen(&session.client, enabled);
    let owner = Rc::clone(session);
    session.spawn(ctx, async move {
        let social = &owner.social;
        let mut book = Book::default();
        let mut published = Published::default();
        let mut event = None;
        loop {
            let now = social.now();
            let focus = Rc::clone(&social.focus.borrow());
            let current =
                if social.enabled(&owner) { social.settings.get() } else { SocialSharing::default() };
            gate.send_if_modified(|v| {
                if *v == current {
                    false
                } else {
                    *v = current;
                    true
                }
            });
            // A short blur or toggling off and on may coalesce into a single wake.
            let reset = social.invalidated.take();
            let revoked = social.revoked.take();
            if reset != SocialSharing::default() || !revoked.is_empty() {
                event = None;
                while incoming.try_recv().is_ok() {}
            }
            book.sharing(current, reset);
            let eligible = |p: &Peer| !revoked.contains(&p.user) && social.eligible(&owner, p);
            book.visited.retain(|p| current.profile && social.cards.borrow().contains(p) && eligible(p));
            book.prune(now, |peer| focus.contains(peer), eligible);
            drop(revoked);
            publish(&owner, &book, &mut published);
            if !social.enabled(&owner) {
                while incoming.try_recv().is_ok() {}
                event = None;
            } else {
                // A privacy/focus change also cancels outstanding discovery, retries and sends.
                select_biased! {
                    _ = changes.changed().fuse() => continue,
                    () = Box::pin(process(&owner, &mut book, &focus, event.take())).fuse() => {}
                }
                publish(&owner, &book, &mut published);
            }
            // A long key lookup can cross an expiry. Re-enter immediately
            // instead of skipping that deadline until unrelated input arrives.
            let next = book.next(now, !focus.is_empty() && social.enabled(&owner));
            let now = social.now();
            if next.is_some_and(|t| t <= now.tick) {
                continue;
            }
            let timer = async {
                if let Some(t) = next {
                    sleep(Duration::from_millis((t - now.tick) as u64)).await;
                } else {
                    std::future::pending::<()>().await;
                }
            };
            select_biased! {
                _ = changes.changed().fuse() => {},
                _ = refresh.changed().fuse() => {},
                () = Box::pin(timer).fuse() => {},
                item = Box::pin(incoming.recv()).fuse() => {
                    let Some(item) = item else {return};
                    event = Some(item);
                }
            }
        }
    });
}

#[derive(Default)]
struct Published {
    last: Arc<[ContactSignal]>,
    scratch: Vec<ContactSignal>,
}

fn publish(session: &Session, book: &Book, previous: &mut Published) {
    let now = session.social.now();
    let native = session.social.native.borrow();
    let cards = session.social.cards.borrow();
    previous.scratch.clear();
    previous.scratch.extend(
        book.queries
            .iter()
            .filter(|q| q.request == Kind::PresenceRequest || cards.contains(&q.peer))
            .filter_map(|q| q.signal(now, native.get(&q.peer.user).copied())),
    );
    if previous.scratch != *previous.last {
        previous.last = previous.scratch.drain(..).collect();
        session.emit(Event::ContactSignals(Arc::clone(&previous.last)));
    }
}

async fn process(session: &Session, book: &mut Book, focus: &[Peer], incoming: Option<Incoming>) {
    let social = &session.social;
    let receiving = incoming.is_some();
    if let Some(event) = incoming.filter(|event| social.permits(event.kind)) {
        let now = social.now();
        match event.kind {
            Kind::PresenceRequest => {
                if let Some(room) = &event.packet.room_id
                    && social.eligible(session, &Peer { user: event.sender.clone(), room: room.clone() })
                {
                    book.subscribe(event, now);
                }
            }
            Kind::PresenceSnapshot | Kind::ProfileSnapshot => {
                if let Some(q) = book.queries.iter_mut().find(|q| q.accepts(&event, now))
                    && (q.request == Kind::PresenceRequest || social.cards.borrow().contains(&q.peer))
                    && social.member(session, &q.peer).await
                    && let Ok(devices) = transport::devices(&session.client, &event.sender, false).await
                    && devices.iter().any(|d| event.endpoint.matches(d))
                {
                    q.apply(event, social.now());
                }
                // Snapshots can only update an existing query, never fan out.
                return;
            }
            Kind::ProfileRequest => {
                if let Some(room) = &event.packet.room_id {
                    let peer = Peer { user: event.sender.clone(), room: room.clone() };
                    if social.eligible(session, &peer)
                        && book.admit(&event, now)
                        && social.member(session, &peer).await
                        && let Ok(style) = crate::profile::local(session).await
                        && style != salve_api::ProfileStyle::default()
                        && let Ok(value) = crate::profile::encode(&style)
                    {
                        let mut packet = event.packet;
                        packet.room_id = None;
                        packet.issued_at_ms = social.now().wall.max(packet.issued_at_ms);
                        packet.profile = Some(value);
                        book.record_send(now);
                        let result =
                            transmit(session, &peer, Some(&event.endpoint), Kind::ProfileSnapshot, &packet)
                                .await;
                        book.outcome(result.map(drop), social.now());
                    }
                }
            }
        }
    }
    let mode = social.mode.get();
    let now = social.now();
    if book.ready(now) && book.watchers.iter().any(|w| w.needs_update(now, mode)) {
        sleep(Duration::from_millis(300)).await;
    }
    let mut index = 0;
    while index < book.watchers.len() {
        let now = social.now();
        if !book.ready(now) {
            break;
        }
        let Some(packet) = book.watchers[index].update(now, mode) else {
            index += 1;
            continue;
        };
        book.record_send(now);
        let watcher = &mut book.watchers[index];
        let result =
            transmit(session, &watcher.peer, Some(&watcher.origin), Kind::PresenceSnapshot, &packet).await;
        match &result {
            Ok(recipients) if recipients.is_empty() => {
                // Never resume a subscription whose authenticated origin was lost.
                book.watchers.swap_remove(index);
                continue;
            }
            Ok(_) => watcher.sent(mode, &packet),
            Err(_) => {}
        }
        book.outcome(result.map(drop), social.now());
        index += 1;
    }
    if receiving {
        return;
    }
    for peer in focus {
        if !social.eligible(session, peer) {
            continue;
        }
        for kind in [Kind::PresenceRequest, Kind::ProfileRequest] {
            if !social.interested(peer, kind) || !book.pending(peer, kind, social.now()) {
                continue;
            }
            // A fresh login can show a direct chat before the peer's member
            // event reaches the SDK store. The existing member load wakes us
            // when it finishes. A room summary alone cannot authorize a send.
            if !social.member(session, peer).await {
                break;
            }
            let now = social.now();
            if !social.interested(peer, kind) || !book.reserve(peer, kind, now) {
                continue;
            }
            let Ok(id) = crate::session::random_hex::<16>() else { continue };
            let packet = Packet {
                v: 1,
                request_id: id,
                issued_at_ms: now.wall,
                expires_at_ms: now.wall + WINDOW,
                room_id: Some(peer.room.clone()),
                availability: None,
                profile: None,
            };
            book.record_send(now);
            let result = transmit(session, peer, None, kind, &packet).await;
            let outcome = result.map(|targets| {
                if !targets.is_empty() {
                    book.open(peer.clone(), kind, &packet, targets, now);
                }
            });
            book.outcome(outcome, social.now());
        }
    }
}

async fn transmit(
    session: &Session,
    peer: &Peer,
    origin: Option<&Endpoint>,
    kind: Kind,
    packet: &Packet,
) -> Result<Vec<Endpoint>, FailureKind> {
    let operation = async {
        // Requests checked membership before reserving. Replies can originate
        // from a previous subscription and must check again before discovery.
        if origin.is_some() && !session.social.member(session, peer).await {
            return Ok(vec![]);
        }
        let mut devices = transport::devices(&session.client, &peer.user, origin.is_none()).await?;
        if let Some(origin) = origin {
            devices.retain(|d| origin.matches(d));
        }
        if devices.is_empty()
            || !session.social.member(session, peer).await
            || !session.social.interested(peer, kind)
        {
            return Ok(vec![]);
        }
        transport::send(&session.client, &devices, kind, packet).await
    };
    timeout(operation, Duration::from_secs(8)).await.map_err(|_| FailureKind::ServerUnavailable)?
}
