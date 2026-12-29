//! Announce this device's availability and track recent peers and visible members.

use crate::{
    actor::Ctx,
    error::{self, Result},
    session::Session,
};
use futures_channel::{
    mpsc::{self, UnboundedReceiver, UnboundedSender},
    oneshot,
};
use futures_util::{FutureExt, StreamExt, select, stream};
use matrix_sdk::{
    Client,
    ruma::{OwnedRoomId, OwnedUserId, UserId, presence::PresenceState},
    sleep::sleep,
    timeout::timeout,
};
use salve_api::{
    Availability, Event, Failure, FailureKind, Membership, Outcome, OwnPresence, Presence, Room, RoomKind,
};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::Duration,
};
use tokio::sync::broadcast;

const INTERVAL: Duration = Duration::from_secs(25);
const MAX_MEMBERS: usize = 50;
const RECENT_CHATS: usize = 50;
const PARALLEL: usize = 4;
type Snapshot = (Presence, Option<Arc<str>>);

struct Change {
    mode: Availability,
    status: Option<Arc<str>>,
    reply: oneshot::Sender<Result<Outcome>>,
}

pub(crate) struct Receivers {
    changes: UnboundedReceiver<Change>,
    pokes: UnboundedReceiver<()>,
}

pub(crate) struct Presences {
    known: RefCell<HashMap<OwnedUserId, Snapshot>>,
    own: RefCell<OwnPresence>,
    supported: Cell<bool>,
    requested: Cell<Availability>,
    direct: RefCell<HashSet<OwnedUserId>>,
    members: RefCell<HashMap<OwnedRoomId, Vec<OwnedUserId>>>,
    poke: UnboundedSender<()>,
    change: UnboundedSender<Change>,
    pub(crate) changed: broadcast::Sender<()>,
}

impl Presences {
    pub(crate) fn new(mode: Availability) -> (Self, Receivers) {
        let (poke, pokes) = mpsc::unbounded();
        let (change, changes) = mpsc::unbounded();
        let presences = Self {
            known: RefCell::default(),
            own: RefCell::new(OwnPresence { mode, observed: Presence::Unknown, status: None }),
            supported: Cell::new(false),
            requested: Cell::new(mode),
            direct: RefCell::default(),
            members: RefCell::default(),
            poke,
            change,
            changed: broadcast::channel(1).0,
        };
        (presences, Receivers { pokes, changes })
    }

    pub(crate) async fn set(
        &self,
        social: &crate::social::Social,
        mode: Availability,
        status: Option<Arc<str>>,
    ) -> Result<Outcome> {
        if !mode.valid_status(status.as_deref().unwrap_or_default()) {
            return Err(Failure::new(FailureKind::PermissionDenied, "Invalid presence message"));
        }
        let status = status.filter(|v| !v.trim().is_empty());
        let (reply, response) = oneshot::channel();
        let cancelled = || Failure::new(FailureKind::Cancelled, "Presence session closed");
        self.change.unbounded_send(Change { mode, status, reply }).map_err(|_| cancelled())?;
        // Stop the extension immediately, even if a native heartbeat is in flight.
        // A prior queued change must not re-enable sharing in the meantime.
        self.requested.set(mode);
        if mode == Availability::Invisible {
            social.set_mode(mode);
        }
        response.await.map_err(|_| cancelled())?
    }

    fn observe(&self, presence: Presence) {
        if matches!(presence, Presence::Online | Presence::Away) {
            self.supported.set(true);
        }
    }

    fn confirmed(&self, snapshot: Snapshot) -> Snapshot {
        self.observe(snapshot.0);
        if self.supported.get() { snapshot } else { (Presence::Unknown, None) }
    }

    pub(crate) async fn profile(&self, client: &Client, user: &UserId) -> Snapshot {
        if let Ok(value) = read(client, user).await {
            return self.confirmed(value);
        }
        (Presence::Unknown, None)
    }

    pub(crate) fn get(&self, user: &UserId) -> Presence {
        self.known.borrow().get(user).map_or(Presence::Unknown, |value| value.0)
    }

    pub(crate) fn snapshot(&self, user: &UserId) -> Snapshot {
        self.known.borrow().get(user).cloned().unwrap_or((Presence::Unknown, None))
    }

    /// A room snapshot is ordered by recent activity. Drop old partners when
    /// they leave the list and skip invitations from unknown accounts.
    pub(crate) fn track_chats(&self, rooms: &[Arc<Room>]) {
        let direct = rooms
            .iter()
            .filter_map(|room| match &room.kind {
                RoomKind::Direct { with, .. } if room.membership == Membership::Joined => {
                    UserId::parse(with.id.as_str()).ok()
                }
                _ => None,
            })
            .take(RECENT_CHATS)
            .collect::<HashSet<_>>();
        if *self.direct.borrow() != direct {
            self.direct.replace(direct);
            let _ = self.poke.unbounded_send(());
        }
    }

    pub(crate) fn watch<'a>(&self, room: OwnedRoomId, users: impl Iterator<Item = &'a salve_api::UserId>) {
        let users = users.take(MAX_MEMBERS).filter_map(|id| UserId::parse(id.as_str()).ok()).collect();
        let previous = self.members.borrow_mut().insert(room.clone(), users);
        if previous.as_ref() != self.members.borrow().get(&room) {
            let _ = self.poke.unbounded_send(());
        }
    }

    pub(crate) fn unwatch(&self, room: &matrix_sdk::ruma::RoomId) {
        if self.members.borrow_mut().remove(room).is_some() {
            let _ = self.poke.unbounded_send(());
        }
    }

    fn targets(&self) -> HashSet<OwnedUserId> {
        let mut targets = self.direct.borrow().clone();
        targets.extend(self.members.borrow().values().flatten().cloned());
        targets
    }
}

fn state(mode: Availability) -> PresenceState {
    match mode {
        Availability::Online | Availability::Busy => PresenceState::Online,
        Availability::Away => PresenceState::Unavailable,
        Availability::Invisible => PresenceState::Offline,
    }
}

pub(crate) async fn prepare(client: &Client, mode: Availability) -> Result<()> {
    // Set the SDK's default before its first sync, including on session restore.
    client.set_presence(state(mode), None, false).await.map_err(error::sdk)
}

/// Presence with the status message exactly as the provider stores it.
async fn fetch(client: &Client, user: &UserId) -> Result<(Presence, Option<String>)> {
    let response = client.fetch_presence(user).await.map_err(error::sdk)?;
    let presence = match response.presence {
        PresenceState::Online => Presence::Online,
        PresenceState::Unavailable => Presence::Away,
        PresenceState::Offline => Presence::Offline,
        _ => Presence::Unknown,
    };
    Ok((presence, response.status_msg.filter(|s| !s.is_empty())))
}

/// The part of a status message Salve can show.
fn displayable(status: &str) -> Option<Arc<str>> {
    let status = status.trim();
    (!status.is_empty() && Availability::Online.valid_status(status)).then(|| status.into())
}

async fn read(client: &Client, user: &UserId) -> Result<Snapshot> {
    let (presence, status) = fetch(client, user).await?;
    Ok((presence, status.as_deref().and_then(displayable)))
}

fn report(session: &Session, mode: Availability, reported: Snapshot) {
    let (observed, status) = reported;
    let next = OwnPresence { mode, observed, status };
    let p = &session.presence;
    if *p.own.borrow() != next {
        p.own.replace(next.clone());
        session.emit(Event::OwnPresence(next));
        let _ = p.poke.unbounded_send(());
    }
}

/// Only the announcing task writes presence. Changes do not wait for the
/// potentially much longer roster refresh, and a heartbeat cannot race a save.
async fn publish(session: &Session, mode: Availability, status: Option<&str>) -> Result<()> {
    let client = &session.client;
    let me = session.own_user()?;
    let send = || client.set_presence(state(mode), status.map(str::to_owned), true);
    if let Err(error) = send().await {
        // A manual save may follow the login heartbeat by just a few seconds.
        // Repeating this idempotent PUT once is safe. Respect long retry hints
        // by returning them to the UI instead of blocking subsequent changes.
        let FailureKind::RateLimited { retry_after_secs: Some(seconds @ 1..=8) } = error::kind(&error) else {
            return Err(error::sdk(error));
        };
        sleep(Duration::from_secs(u64::from(seconds))).await;
        if session.closed.get() {
            return Err(Failure::new(FailureKind::Cancelled, "Presence session closed"));
        }
        send().await.map_err(error::sdk)?;
    }
    let (observed, stored) = fetch(client, me).await?;
    // Some providers accept every update but always report offline.
    session.presence.observe(observed);
    let confirmed = observed == mode.requested() && status == stored.as_deref();
    report(session, mode, (observed, stored.as_deref().and_then(displayable)));
    if !confirmed {
        return Err(Failure::new(
            FailureKind::PresenceUnconfirmed,
            "The provider reported a different presence",
        ));
    }
    Ok(())
}

async fn change(ctx: &Ctx, session: &Session, mode: Availability, status: Option<&str>) -> Result<Outcome> {
    if session.closed.get() {
        return Err(Failure::new(FailureKind::Cancelled, "Presence session closed"));
    }
    if !session.online.get() && status.is_some() {
        return Err(Failure::new(FailureKind::Offline, "A connection is required for a status message"));
    }
    session.save_availability(ctx, mode)?;
    if session.presence.requested.get() == mode {
        session.social.set_mode(mode);
    }
    prepare(&session.client, mode).await?;
    report(session, mode, (Presence::Unknown, None));
    if session.online.get() {
        publish(session, mode, status).await?;
    }
    Ok(Outcome::Done)
}

async fn announce(ctx: Rc<Ctx>, session: Rc<Session>, mut changes: UnboundedReceiver<Change>) {
    loop {
        let mode = session.presence.own.borrow().mode;
        if session.online.get()
            && let Ok(me) = session.own_user()
        {
            // Preserve an update made by another Matrix client. Do not copy
            // a status message into the saved session or an invisible update.
            let status = if mode == Availability::Invisible {
                Ok(None)
            } else {
                // Send it back unfiltered, or the heartbeat would erase what Salve cannot show.
                fetch(&session.client, me).await.map(|(_, status)| status)
            };
            match status {
                Ok(status) => {
                    if publish(&session, mode, status.as_deref()).await.is_err() {
                        log::debug!("Provider did not confirm presence");
                    }
                }
                Err(_) => log::debug!("Presence refresh deferred to preserve the current status"),
            }
        }
        loop {
            let wait = if session.online.get() { INTERVAL } else { Duration::from_secs(1) };
            let mut timer = Box::pin(sleep(wait)).fuse();
            select! {
                () = timer => break,
                next = changes.next() => {
                    let Some(request) = next else { return };
                    let result = change(&ctx, &session, request.mode, request.status.as_deref()).await;
                    let _ = request.reply.send(result);
                }
            }
        }
    }
}

pub(crate) async fn leave(client: &Client) {
    let offline = client.set_presence(PresenceState::Offline, None, true);
    if !matches!(timeout(offline, Duration::from_secs(1)).await, Ok(Ok(()))) {
        log::debug!("Could not clear presence on exit");
    }
}

pub(crate) fn watch(ctx: &Rc<Ctx>, session: &Rc<Session>, receivers: Receivers) {
    session.emit(Event::OwnPresence(session.presence.own.borrow().clone()));
    session.spawn(ctx, announce(Rc::clone(ctx), Rc::clone(session), receivers.changes));
    session.spawn(ctx, run(Rc::clone(session), receivers.pokes));
}

async fn run(session: Rc<Session>, mut pokes: UnboundedReceiver<()>) {
    loop {
        if session.online.get()
            && let Ok(me) = session.own_user()
        {
            let client = &session.client;
            // A peer may be online even if our own heartbeat was not confirmed.
            let targets = session
                .presence
                .targets()
                .into_iter()
                .filter(|user| *user != me && !session.is_ignored(user));
            let mut found: HashMap<_, _> = stream::iter(targets)
                .map(|user| async move { read(client, &user).await.ok().map(|value| (user, value)) })
                .buffer_unordered(PARALLEL)
                .filter_map(std::future::ready)
                .collect()
                .await;
            for (presence, _) in found.values() {
                session.presence.observe(*presence);
            }
            // Until there is evidence of support, offline responses are
            // indistinguishable from a provider with presence disabled.
            if !session.presence.supported.get() {
                found.clear();
            }
            let own = session.presence.own.borrow();
            found.insert(me.to_owned(), session.presence.confirmed((own.observed, own.status.clone())));
            session.social.observe_focused(|user| found.get(user).map(|(state, _)| *state));
            if *session.presence.known.borrow() != found {
                session.presence.known.replace(found);
                let _ = session.presence.changed.send(());
                let _ = session.rooms_dirty.unbounded_send(None);
            }
        }
        let wait = if session.online.get() { INTERVAL } else { Duration::from_secs(1) };
        let mut timer = Box::pin(sleep(wait)).fuse();
        select! {
            () = timer => {}
            poke = pokes.next() => {
                if poke.is_none() {
                    return;
                }
                sleep(Duration::from_millis(500)).await;
                while let Some(Some(())) = pokes.next().now_or_never() {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_member_list_only_observes_the_first_fifty_natively() {
        let members: Vec<_> =
            (0..10_000).map(|n| salve_api::UserId::new(format!("@user{n}:example.org"))).collect();
        let space = matrix_sdk::ruma::room_id!("!test:example.org");
        let (presence, _rx) = Presences::new(Availability::Online);
        let mut visited = 0;
        presence.watch(space.into(), members.iter().inspect(|_| visited += 1));
        assert_eq!(visited, MAX_MEMBERS);
        let targets = presence.targets();
        assert_eq!(targets.len(), MAX_MEMBERS);
        assert!(!targets.contains(matrix_sdk::ruma::user_id!("@user50:example.org")));
        presence.unwatch(space);
        assert!(presence.targets().is_empty());
    }

    #[test]
    fn an_online_peer_can_confirm_support_even_without_our_heartbeat() {
        let (presence, _) = Presences::new(Availability::Online);
        assert_eq!(presence.confirmed((Presence::Offline, None)).0, Presence::Unknown);
        assert_eq!(presence.confirmed((Presence::Away, None)).0, Presence::Away);
        assert_eq!(presence.confirmed((Presence::Offline, None)).0, Presence::Offline);
    }
}
