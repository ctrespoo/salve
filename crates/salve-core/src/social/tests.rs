use super::*;
use salve_api::{RoomId, UserId as Id};

#[cfg(windows)]
#[test]
fn invisible_suppresses_the_extension_before_the_native_task_answers() {
    let social = Social::new(SocialSharing { presence: true, profile: true }, Availability::Online);
    let (presence, _receivers) = crate::presence::Presences::new(Availability::Online);
    let pending = presence.set(&social, Availability::Invisible, None);
    assert!(pending.now_or_never().is_none());
    assert_eq!(social.mode.get(), Availability::Invisible);
}

#[test]
fn no_observations_while_invisible_or_sharing_only_a_profile() {
    let user = matrix_sdk::ruma::user_id!("@friend:example.org");
    let target =
        SocialTarget { user: Id::new(user.as_str()), room: RoomId::new("!test:example.org"), card: true };
    let social = Social::new(SocialSharing { presence: false, profile: true }, Availability::Online);
    social.focus(true, &[target]).unwrap();
    social.observe(user, Presence::Online);
    assert!(social.native.borrow().is_empty());
    social.observe_focused(|_| panic!("profile sharing alone must not read presence"));
    social.set_mode(Availability::Invisible);
    social.configure(SocialSharing { presence: true, profile: true });
    social.observe(user, Presence::Online);
    assert!(social.native.borrow().is_empty());
    social.observe_focused(|_| panic!("invisible must not read presence"));
    social.set_mode(Availability::Away);
    social.observe(user, Presence::Offline);
    social.observe(user, Presence::Unknown);
    assert_eq!(social.native.borrow().get(user).unwrap().0, Presence::Offline);
}

#[test]
fn closing_the_card_while_loading_preserves_only_chat_interest() {
    let social = Social::new(SocialSharing { presence: true, profile: true }, Availability::Online);
    let mut target = SocialTarget {
        user: Id::new("@friend:example.org"),
        room: RoomId::new("!test:example.org"),
        card: true,
    };
    social.focus(true, std::slice::from_ref(&target)).unwrap();
    let peer = social.focus.borrow()[0].clone();
    assert!(social.interested(&peer, Kind::ProfileRequest));
    target.card = false;
    social.focus(true, &[target]).unwrap();
    assert!(social.interested(&peer, Kind::PresenceRequest));
    assert!(!social.interested(&peer, Kind::ProfileRequest));
    social.focus(false, &[]).unwrap();
    assert!(!social.interested(&peer, Kind::PresenceRequest));
}

#[test]
fn removing_and_immediately_readding_a_contact_still_revokes_the_old_lease() {
    let social = Social::new(SocialSharing { presence: true, profile: true }, Availability::Online);
    let user = matrix_sdk::ruma::user_id!("@friend:example.org");
    let other = matrix_sdk::ruma::user_id!("@other:example.org");
    let both = BTreeSet::from([user.to_owned(), other.to_owned()]);
    social.contacts(&both);
    social.contacts(&BTreeSet::from([other.to_owned()]));
    social.contacts(&both);
    assert_eq!(social.revoked.take(), BTreeSet::from([user.to_owned()]));
    assert_eq!(*social.contacts.borrow(), both);
}

#[test]
fn roster_size_does_not_expand_interest() {
    let users: BTreeSet<_> = (0..100).map(|i| UserId::parse(format!("@u{i}:example.org")).unwrap()).collect();
    let targets: Vec<_> = users
        .iter()
        .enumerate()
        .map(|(i, user)| SocialTarget {
            user: Id::new(user.as_str()),
            room: RoomId::new(format!("!r{i}:example.org")),
            card: false,
        })
        .collect();
    let found: HashMap<_, _> = users.iter().map(|user| (user.clone(), Presence::Online)).collect();
    for count in [0, 1, 5, 100] {
        let social = Social::new(SocialSharing { presence: true, profile: false }, Availability::Online);
        social.contacts(&users);
        social.focus(true, &targets[..count]).unwrap();
        let start = web_time::Instant::now();
        for _ in 0..1000 {
            for (user, state) in &found {
                social.observe(user, *state);
            }
        }
        let baseline = start.elapsed();
        let reference = social.native.take();
        let mut lookups = 0;
        let start = web_time::Instant::now();
        for _ in 0..1000 {
            social.observe_focused(|user| {
                lookups += 1;
                found.get(user).copied()
            });
        }
        let elapsed = start.elapsed();
        assert_eq!(lookups, 1000 * count.min(MAX_FOCUS));
        assert!(reference.iter().all(|(id, (state, _))| social.native.borrow()[id].0 == *state));
        assert_eq!(social.focus.borrow().len(), count.min(5));
        assert_eq!(social.native.borrow().len(), count.min(5));
        println!("targets={count} / 100 contacts / 1000 polls, full {baseline:?}, focused {elapsed:?}");
        social.focus(false, &targets).unwrap();
        assert!(social.focus.borrow().is_empty() && social.native.borrow().is_empty());
    }
}
