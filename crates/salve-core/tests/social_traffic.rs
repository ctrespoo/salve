//! Exclusive access to the aggregate counters is required during this run.
#![cfg(windows)]
mod support;

use salve_api::*;
use serde_json::{Value, json};
use std::{process::Command as Process, sync::Arc, thread, time::Duration};
use support::{Raw, join_and_open, now_ms, register};

fn counts(label: &str) -> u64 {
    let output = Process::new("curl")
        .args(["-sf", "-X", "DELETE", "http://127.0.0.1:18018/metrics"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let stats: Value = serde_json::from_slice(&output.stdout).unwrap();
    let requests = stats["send"].as_u64().unwrap_or_default();
    if !label.is_empty() {
        println!("{label} {stats}");
        // Every target in this fixture has exactly one eligible device.
        for key in ["encrypted", "users", "devices"] {
            assert_eq!(stats[key].as_u64().unwrap_or_default(), requests, "{label} / {key}");
        }
    }
    requests
}

#[test]
#[ignore = "requires exclusive use of infra/dev/social.ps1"]
fn one_sided_contacts_and_a_restored_invisible_device_do_not_respond() {
    assert_eq!(support::server().as_ref(), "127.0.0.1:18018");
    let tag = now_ms();
    let (mut a, first) = register("contact", &format!("ask{tag}"));
    let dir = support::data_dir("hidden");
    let (mut b, second) = support::register_at("private", &format!("hide{tag}"), &dir);
    let room = a.room(Command::StartDirect(second.user_id.clone()));
    join_and_open(&mut a, &mut b, &room);
    let enabled = SocialSharing { presence: true, profile: true };
    let focus = |who: &UserId| Command::SocialFocus {
        foreground: true,
        targets: [SocialTarget { user: who.clone(), room: room.clone(), card: true }].into(),
    };
    for device in [&mut a, &mut b] {
        device.ok(Command::SetSocialSharing(enabled));
        device.ok(Command::SetDeviceStyle(ProfileStyle { gradient: true, ..Default::default() }));
        device.ok(Command::SocialFocus { foreground: true, targets: Arc::default() });
    }
    b.ok(Command::SetContact { user: first.user_id.clone(), saved: true });
    let settle = || thread::sleep(Duration::from_secs(3));
    settle();
    counts("");
    a.ok(focus(&second.user_id));
    settle();
    assert_eq!(counts("unsaved target"), 0);
    b.ok(focus(&first.user_id));
    settle();
    b.assert_one_reply_each();
    assert!(b.state.signals.is_empty());
    assert_eq!(counts("one-sided requests only"), 2);
    if let Err(failure) = b.call(Command::SetPresence { mode: Availability::Invisible, status: None }) {
        assert_eq!(failure.kind, FailureKind::PresenceUnconfirmed);
    }
    drop(b);
    let mut hidden = support::Device::start("private-restored", &dir);
    assert_eq!(hidden.signed_in().user_id, second.user_id);
    hidden.online();
    hidden.wait("saved contact restored", |s| s.contacts.contains(&first.user_id).then_some(()));
    assert_eq!(hidden.state.sharing, enabled);
    assert_eq!(hidden.state.own_presence.as_ref().unwrap().mode, Availability::Invisible);
    hidden.ok(focus(&first.user_id));
    settle();
    assert_eq!(counts("restored invisible with an open card"), 0);
    a.ok(Command::SetContact { user: second.user_id, saved: true });
    settle();
    a.assert_one_reply_each();
    hidden.assert_one_reply_each();
    assert_eq!(counts("no response from invisible device"), 2);
    assert!(a.state.signals.is_empty() && hidden.state.signals.is_empty());
}

#[test]
#[ignore = "requires exclusive use of infra/dev/social.ps1"]
fn leaving_a_direct_chat_revokes_both_signals_even_after_rejoining() {
    assert_eq!(support::server().as_ref(), "127.0.0.1:18018");
    let tag = now_ms();
    let (mut viewer, me) = register("viewer", &format!("view{tag}"));
    let (mut peer, them) = register("peer", &format!("peer{tag}"));
    let room = viewer.room(Command::StartDirect(them.user_id.clone()));
    join_and_open(&mut viewer, &mut peer, &room);
    let style = ProfileStyle { decoration: ProfileDecoration::Spark, ..Default::default() };
    peer.ok(Command::SetDeviceStyle(style.clone()));
    for (device, user) in [(&mut viewer, &them.user_id), (&mut peer, &me.user_id)] {
        device.ok(Command::SetContact { user: user.clone(), saved: true });
        device.ok(Command::SetSocialSharing(SocialSharing { presence: true, profile: true }));
        device.ok(Command::SocialFocus { foreground: true, targets: Arc::default() });
    }
    let card = Command::SocialFocus {
        foreground: true,
        targets: [SocialTarget { user: them.user_id.clone(), room: room.clone(), card: true }].into(),
    };
    viewer.ok(card.clone());
    viewer.wait("both signals on the open card", |s| {
        (s.signals.iter().any(|v| v.presence == Some(Presence::Online))
            && s.signals.iter().any(|v| v.style.as_ref() == Some(&style)))
        .then_some(())
    });
    peer.ok(Command::Leave(room.clone()));
    viewer.wait("membership and both signals removed", |s| {
        (s.room(&room)?.member_count == 1 && s.signals.is_empty()).then_some(())
    });
    peer.wait("old room forgotten", |s| s.room(&room).is_none().then_some(()));
    assert!(viewer.state.contacts.contains(&them.user_id));
    assert!(peer.state.contacts.contains(&me.user_id));

    // Keep the card open. Neither the cached profile nor the previous
    // subscriber may become valid again inside the original window.
    assert_eq!(viewer.room(Command::StartDirect(them.user_id)), room);
    join_and_open(&mut viewer, &mut peer, &room);
    peer.assert_one_reply_each();
    counts("");
    viewer.ok(card);
    if let Err(failure) = peer.call(Command::SetPresence { mode: Availability::Away, status: None }) {
        assert_eq!(failure.kind, FailureKind::PresenceUnconfirmed);
    }
    thread::sleep(Duration::from_secs(2));
    viewer.assert_one_reply_each();
    assert!(viewer.state.signals.is_empty());
    assert_eq!(counts("rejoined without fresh interest"), 0);
}

#[test]
#[ignore = "requires exclusive use of infra/dev/social.ps1 for about three minutes"]
fn five_contacts_and_idle_expiry() {
    assert_eq!(support::server().as_ref(), "127.0.0.1:18018");
    let tag = now_ms();
    let name = format!("viewer{tag}");
    let (mut viewer, me) = register("viewer", &name);
    let raw = Raw::login(&name);
    let mut contacts =
        (0..95).map(|i| format!("@simulation{i}:salve-dev-core-synapse:8448")).collect::<Vec<_>>();
    let mut peers = Vec::new();
    let mut targets = Vec::new();
    let enabled = SocialSharing { presence: true, profile: false };
    for i in 0..5 {
        let (mut peer, account) = register("peer", &format!("watched{i}{tag}"));
        let room = viewer.room(Command::StartDirect(account.user_id.clone()));
        join_and_open(&mut viewer, &mut peer, &room);
        peer.ok(Command::SetContact { user: me.user_id.clone(), saved: true });
        peer.ok(Command::SetSocialSharing(enabled));
        peer.ok(Command::SocialFocus { foreground: true, targets: Arc::default() });
        contacts.push(account.user_id.to_string());
        targets.push(SocialTarget { user: account.user_id, room, card: false });
        peers.push(peer);
    }
    support::request(
        "PUT",
        &format!("/user/{}/account_data/io.github.ctrespoo.salve.contacts", raw.user),
        &raw.token,
        &json!({"users":contacts}),
    );
    viewer.wait("100 saved contacts", |s| (s.contacts.len() == 100).then_some(()));
    let focus = |n| Command::SocialFocus { foreground: true, targets: Arc::from(&targets[..n]) };
    thread::sleep(Duration::from_secs(2));
    counts("");
    viewer.ok(focus(5));
    thread::sleep(Duration::from_secs(2));
    assert_eq!(counts("disabled, five focused"), 0);
    viewer.ok(focus(0));
    viewer.ok(Command::SetSocialSharing(enabled));
    thread::sleep(Duration::from_secs(2));
    assert_eq!(counts("enabled, none focused"), 0);
    for (n, label, expected) in [(1, "one", 2), (5, "five including first", 8)] {
        viewer.ok(focus(n));
        viewer.wait("presence replies", |s| (s.signals.len() == n).then_some(()));
        assert_eq!(counts(label), expected);
        viewer.ok(focus(n));
        viewer.assert_one_reply_each();
        assert_eq!(counts("repeated focus"), 0);
    }
    viewer.ok(focus(0));
    viewer.wait("background expiry", |s| s.signals.is_empty().then_some(()));
    counts("");
    thread::sleep(Duration::from_secs(123));
    assert_eq!(counts("idle past expiry"), 0);
    for peer in &mut peers {
        if let Err(failure) = peer.call(Command::SetPresence { mode: Availability::Busy, status: None }) {
            assert_eq!(failure.kind, FailureKind::PresenceUnconfirmed);
        }
    }
    thread::sleep(Duration::from_secs(1));
    assert_eq!(counts("changes after expiry"), 0);
}
