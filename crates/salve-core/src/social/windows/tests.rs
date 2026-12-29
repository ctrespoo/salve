use super::*;
use matrix_sdk::ruma::{DeviceId, UserId as MatrixId, room_id};

fn peer(i: usize) -> Peer {
    Peer {
        user: MatrixId::parse(format!("@p{i}:example.org")).unwrap(),
        room: room_id!("!x:example.org").into(),
    }
}
fn endpoint(id: &str) -> Endpoint {
    Endpoint { id: <&DeviceId>::from(id).to_owned(), key: id.to_owned() }
}
fn request() -> Packet {
    Packet {
        v: 1,
        request_id: "a".repeat(32),
        issued_at_ms: 10_000,
        expires_at_ms: 130_000,
        room_id: Some(peer(0).room),
        availability: None,
        profile: None,
    }
}
fn now(tick: i64) -> Now {
    Now { tick, wall: 10_000 + tick }
}
fn reply(device: &str, t: i64, mode: Availability) -> Incoming {
    let mut packet = request();
    packet.room_id = None;
    packet.availability = Some(mode);
    packet.issued_at_ms += t;
    Incoming { sender: peer(0).user, endpoint: endpoint(device), kind: Kind::PresenceSnapshot, packet }
}

#[test]
fn waiting_for_membership_spends_no_window_and_does_not_mark_the_card_visited() {
    let mut b = Book::default();
    let p = peer(0);
    let requests = [Kind::PresenceRequest, Kind::ProfileRequest];
    for t in [0, 1, 10] {
        for kind in requests {
            assert!(b.pending(&p, kind, now(t)));
        }
        assert!(b.requests.is_empty() && b.sends.is_empty() && b.visited.is_empty());
        assert_eq!(b.next(now(t), true), None);
    }
    for kind in requests {
        assert!(b.reserve(&p, kind, now(12)));
        b.record_send(now(12));
        assert!(!b.pending(&p, kind, now(13)));
    }
    assert_eq!(b.next(now(13), true), Some(12 + WINDOW));
    assert_eq!(b.visited, [p]);
}

#[test]
fn focus_only_never_walks_the_roster_or_renews_while_idle() {
    for count in [0, 1, 5, 100] {
        let mut b = Book::default();
        let roster = (0..100).map(peer).collect::<Vec<_>>();
        for p in roster.iter().take(count) {
            if b.reserve(p, Kind::PresenceRequest, now(0)) {
                b.open(p.clone(), Kind::PresenceRequest, &request(), vec![endpoint("a")], now(0));
                assert!(!b.reserve(p, Kind::PresenceRequest, now(0)));
            }
        }
        assert_eq!(b.queries.len(), count.min(5));
        b.prune(now(1), |_| false, |_| true);
        assert!(b.queries.is_empty());
        assert_eq!(b.next(now(1), false), None);
        b.prune(now(WINDOW), |_| true, |_| true);
        assert!(b.requests.is_empty());
        assert_eq!(b.next(now(WINDOW), true), None);
    }
}

#[test]
fn authenticated_devices_order_replays_offline_and_rollback() {
    let mut b = Book::default();
    b.open(peer(0), Kind::PresenceRequest, &request(), vec![endpoint("a"), endpoint("b")], now(0));
    let q = &mut b.queries[0];
    let away = |d, t| reply(d, t, Availability::Away);
    q.apply(away("a", 10), now(20));
    for mut event in [away("a", 10), away("a", 9), away("c", 11), reply("b", 10, Availability::Invisible)] {
        assert!(!q.accepts(&event, now(20)));
        event.sender = peer(1).user;
        assert!(!q.accepts(&event, now(20)));
    }
    let mut wrong = away("b", 12);
    wrong.packet.request_id = "b".repeat(32);
    assert!(!q.accepts(&wrong, now(20)));
    q.apply(reply("b", 10, Availability::Busy), now(20));
    assert_eq!(q.signal(now(20), None).unwrap().presence, Some(Presence::Busy));
    assert!(q.signal(now(20), Some((Presence::Offline, 10011))).is_none());
    assert!(q.signal(now(20), Some((Presence::Offline, 10009))).is_some());
    q.apply(away("a", 4000), now(21));
    assert!(q.signal(now(23), Some((Presence::Offline, 10022))).is_none());
    assert!(q.signal(Now { tick: WINDOW, wall: 10_000 }, None).is_none());
    b.prune(now(10), |_| true, |_| false);
    assert!(b.queries.is_empty());
}

#[test]
fn a_profile_is_bound_to_one_window_and_removed_on_loss_of_authorization() {
    let mut b = Book::default();
    b.open(peer(0), Kind::ProfileRequest, &request(), vec![endpoint("one")], now(0));
    let mut snapshot = reply("one", 4, Availability::Busy);
    snapshot.kind = Kind::ProfileSnapshot;
    snapshot.packet.availability = None;
    snapshot.packet.profile = Some(serde_json::json!({"bio":"Hi","banner":"https://example.org/private"}));
    b.queries[0].apply(snapshot, now(5));
    let style = b.queries[0].signal(now(6), None).unwrap().style.unwrap();
    assert_eq!(&*style.bio, "Hi");
    assert!(style.banner.is_none());
    let mut later = reply("one", 9, Availability::Busy);
    later.kind = Kind::ProfileSnapshot;
    later.packet.availability = None;
    later.packet.profile = Some(serde_json::json!({"bio":"unsolicited replacement"}));
    assert!(!b.queries[0].accepts(&later, now(10)));
    b.prune(now(11), |_| false, |_| true);
    assert_eq!(b.queries.len(), 1);
    assert!(b.queries[0].signal(Now { wall: 10_000, tick: WINDOW }, None).is_none());
    b.prune(now(12), |_| false, |_| false);
    assert!(b.queries.is_empty());
    assert_eq!(b.next(now(12), false), None);
}

#[test]
fn a_sixth_card_evicts_only_a_closed_card_and_does_not_poll() {
    let mut b = Book::default();
    b.outcome(Err(FailureKind::RateLimited { retry_after_secs: Some(6) }), now(0));
    assert!(!b.reserve(&peer(0), Kind::ProfileRequest, now(1)));
    assert!(b.visited.is_empty());
    for n in 0..MAX_FOCUS {
        assert!(b.reserve(&peer(n), Kind::ProfileRequest, now(8000)));
        b.open(peer(n), Kind::ProfileRequest, &request(), vec![endpoint("first")], now(8000));
        assert!(!b.reserve(&peer(n), Kind::ProfileRequest, now(8000)));
    }
    assert!(!b.reserve(&peer(5), Kind::ProfileRequest, now(8100)));
    b.visited.remove(2);
    assert!(b.pending(&peer(5), Kind::ProfileRequest, now(8150)));
    assert_eq!(b.queries.len(), MAX_FOCUS);
    assert!(b.reserve(&peer(5), Kind::ProfileRequest, now(8200)));
    b.open(peer(5), Kind::ProfileRequest, &request(), vec![endpoint("next")], now(8200));
    assert_eq!(b.queries.len(), MAX_FOCUS);
    assert!(!b.queries.iter().any(|q| q.peer == peer(2)));
    b.visited.clear();
    assert!(!b.reserve(&peer(2), Kind::ProfileRequest, now(8300)));
    b.prune(now(WINDOW + 9000), |_| true, |_| true);
    assert!(!b.reserve(&peer(2), Kind::ProfileRequest, now(WINDOW + 9000)));
    b.visited.clear();
    assert!(b.reserve(&peer(2), Kind::ProfileRequest, now(WINDOW + 9001)));
}

#[test]
fn small_network_delays_allow_renewal_but_short_lifetimes_do_not_bypass_limits() {
    let mut b = Book::default();
    let mut event = Incoming {
        sender: peer(0).user,
        endpoint: endpoint("one"),
        kind: Kind::PresenceRequest,
        packet: request(),
    };
    assert!(b.admit(&event, now(400)));
    b.prune(now(WINDOW), |_| true, |_| true);
    event.packet.issued_at_ms += WINDOW;
    event.packet.expires_at_ms = event.packet.issued_at_ms + 20;
    assert!(b.admit(&event, now(WINDOW + 10)));
    b.prune(now(WINDOW + 40), |_| true, |_| true);
    event.packet.issued_at_ms += 40;
    event.packet.expires_at_ms += 40;
    assert!(!b.admit(&event, now(WINDOW + 41)));
}

#[test]
fn disconnect_reconnect_and_clock_rollback_do_not_restore_an_old_lease() {
    let mut b = Book::default();
    let enabled = SocialSharing { presence: true, profile: true };
    let incoming = || Incoming {
        sender: peer(0).user,
        endpoint: endpoint("one"),
        kind: Kind::PresenceRequest,
        packet: request(),
    };
    b.subscribe(incoming(), now(0));
    assert_eq!(b.watchers.len(), 1);
    for kind in [Kind::PresenceRequest, Kind::ProfileRequest] {
        assert!(b.reserve(&peer(0), kind, now(0)));
        b.open(peer(0), kind, &request(), vec![endpoint("one")], now(0));
    }
    b.sharing(enabled, enabled);
    assert!(b.queries.is_empty() && b.visited.is_empty() && b.watchers.is_empty());
    assert!(!b.reserve(&peer(0), Kind::PresenceRequest, now(500)));
    let rollback = Now { tick: WINDOW + 1, wall: 10_000 };
    b.prune(rollback, |_| true, |_| true);
    b.subscribe(incoming(), rollback);
    assert!(b.watchers.is_empty());
    b.prune(now(WINDOW + 2), |_| true, |_| true);
    let mut new = incoming();
    new.packet.request_id = "e".repeat(32);
    new.packet.issued_at_ms += WINDOW;
    new.packet.expires_at_ms += WINDOW;
    b.subscribe(new, now(WINDOW + 3));
    assert_eq!(b.watchers.len(), 1);
}

#[test]
fn a_profile_request_and_presence_subscription_have_independent_limits() {
    let mut b = Book::default();
    let incoming =
        |kind| Incoming { sender: peer(0).user, endpoint: endpoint("one"), kind, packet: request() };
    let profile = incoming(Kind::ProfileRequest);
    assert!(b.admit(&profile, now(1)));
    assert!(!b.admit(&profile, now(2)));
    b.subscribe(incoming(Kind::PresenceRequest), now(3));
    assert_eq!(b.watchers.len(), 1);
    b.prune(now(WINDOW), |_| true, |_| true);
    assert!(b.watchers.is_empty());
    assert_eq!(b.next(now(WINDOW), false), None);
}

#[test]
fn clock_skew_keeps_fast_changes_ordered_and_inside_the_original_window() {
    let mut b = Book::default();
    let earlier = Now { tick: 1_000, wall: 6_000 };
    let incoming = Incoming {
        sender: peer(0).user,
        endpoint: endpoint("a"),
        kind: Kind::PresenceRequest,
        packet: request(),
    };
    b.subscribe(incoming, earlier);
    let w = &mut b.watchers[0];
    let first = w.update(earlier, Availability::Online).unwrap();
    w.sent(Availability::Online, &first);
    let later = Now { tick: 1_300, wall: 6_300 };
    let second = w.update(later, Availability::Busy).unwrap();
    assert!(second.valid(Kind::PresenceSnapshot, later.wall));
    assert!(second.issued_at_ms > first.issued_at_ms);
    assert_eq!(first.expires_at_ms, second.expires_at_ms);
    w.sent(Availability::Busy, &second);
    assert!(w.update(Now { tick: WINDOW + earlier.tick, ..later }, Availability::Away).is_none());
    for _ in 0..MAX_SENDS {
        b.record_send(now(0));
    }
    assert_eq!(b.next(later, false), Some(WINDOW));
}

#[test]
fn subscriber_updates_are_bounded_and_invisible_never_sends() {
    let mut b = Book::default();
    let incoming = || Incoming {
        sender: peer(0).user,
        endpoint: endpoint("a"),
        kind: Kind::PresenceRequest,
        packet: request(),
    };
    for _ in 0..100 {
        b.subscribe(incoming(), now(1));
    }
    assert_eq!(b.watchers.len(), 1);
    let w = &mut b.watchers[0];
    let update = w.update(now(2), Availability::Online).unwrap();
    assert!(w.needs_update(now(2), Availability::Online));
    w.sent(Availability::Online, &update);
    assert!(w.update(now(3), Availability::Online).is_none());
    assert!(w.update(now(4), Availability::Invisible).is_none());
    assert!(w.update(now(5), Availability::Busy).is_some());
    assert!(w.update(now(WINDOW), Availability::Away).is_none());
    b.prune(now(6), |_| true, |_| false);
    assert!(b.watchers.is_empty());
    b.subscribe(incoming(), now(7));
    assert!(b.watchers.is_empty());
    b.outcome(Err(FailureKind::RateLimited { retry_after_secs: Some(60) }), now(7));
    assert!(!b.ready(now(60_006)));
    assert!(b.ready(now(62_000)));
    for _ in 0..MAX_SENDS {
        b.record_send(now(62_000));
    }
    assert!(!b.ready(now(62_001)));
}
