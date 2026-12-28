//! Matrix notification history must not mark the underlying event read.
#![cfg(windows)]
mod support;

use salve_api::*;
use support::{Device, join_and_open, register, say, see};

fn page(client: &mut Device, from: Option<std::sync::Arc<str>>) -> ActivityPage {
    let Outcome::Activity(list) = client.ok(Command::LoadActivity { from }) else { panic!("notifications") };
    list
}

#[test]
#[ignore = "requires infra/dev"]
fn encrypted_mentions_and_older_pages_without_reading_the_chat() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let (mut lia, owner) = register("activity-a", &format!("owner{tag}"));
    let (mut bia, guest) = register("activity-b", &format!("viewer{tag}"));
    let room = lia.room(Command::StartDirect(guest.user_id.clone()));
    join_and_open(&mut lia, &mut bia, &room);
    let message = format!("Hi {}, two minutes?", guest.user_id);
    say(&mut lia, &room, &message);
    let id = see(&mut bia, &room, &message).event.unwrap();
    lia.wait("delivered", |s| (s.text(&room, &message)?.delivery == Delivery::Delivered).then_some(()));
    let first = page(&mut bia, None);
    let entry = first.items.iter().find(|n| n.message.event == id).expect("an encrypted notification");
    assert!(entry.highlighted);
    assert!(!entry.read);
    assert_eq!(entry.message.sender.id, owner.user_id);
    assert_eq!(entry.room, room);
    assert!(matches!(&entry.message.content, PreviewContent::Text(s) if s.starts_with("Hi ")));
    for n in 0..17 {
        say(&mut lia, &room, &format!("item {n}"));
    }
    let last = see(&mut bia, &room, "item 16").event.unwrap();
    let recent = page(&mut bia, None);
    assert!(recent.items.len() <= 16);
    assert_eq!(recent.items[0].message.event, last);
    assert!(!recent.items.iter().any(|n| n.message.event == id));
    assert!(recent.next.is_some());
    let older = page(&mut bia, recent.next);
    assert!(older.items.iter().any(|n| n.message.event == id && !n.read));
    lia.wait("still not read", |s| (s.text(&room, &message)?.delivery == Delivery::Delivered).then_some(()));
    bia.ok(Command::ReadThrough { room: room.clone(), event: last });
    lia.wait("opened conversation", |s| {
        (s.text(&room, "item 16")?.delivery == Delivery::Read { by: 1 }).then_some(())
    });
    assert!(page(&mut bia, None).items.iter().all(|item| item.read));
    bia.ok(Command::SetIgnored { user: owner.user_id, ignored: true });
    assert!(page(&mut bia, None).items.is_empty());
    lia.assert_one_reply_each();
    bia.assert_one_reply_each();
}

fn keywords(device: &mut Device, change: KeywordChange) -> std::sync::Arc<[AlertWord]> {
    let Outcome::KeywordAlerts(words) = device.ok(Command::KeywordAlerts(change)) else { panic!("alerts") };
    words
}

#[test]
#[ignore = "requires infra/dev"]
fn keyword_rules_sync_without_overwriting_other_clients_and_highlight_encrypted_messages() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let username = format!("phrases{tag}");
    let (mut lia, _) = register("alerts-a", &username);
    let (mut bia, guest) = register("alerts-b", &format!("alerts{tag}"));
    let room = lia.room(Command::StartDirect(guest.user_id));
    join_and_open(&mut lia, &mut bia, &room);
    lia.ok(Command::SetNotifications { room: room.clone(), mode: NotifyMode::MentionsOnly });
    lia.wait("highlights only", |s| (s.room(&room)?.notify == NotifyMode::MentionsOnly).then_some(()));
    let word = AlertWord::new("rehearsal").unwrap();
    let raw = support::Raw::login(&username);
    let external = "/pushrules/global/content/other-client";
    support::request(
        "PUT",
        external,
        &raw.token,
        &serde_json::json!({
            "pattern": "rehearsal", "actions": ["notify"]
        }),
    );
    assert_eq!(raw.get(external)["pattern"], "rehearsal");
    assert!(keywords(&mut lia, KeywordChange::Inspect).is_empty());
    let saved = keywords(&mut lia, KeywordChange::Add(word.clone()));
    assert_eq!(&*saved, std::slice::from_ref(&word));
    let duplicate = AlertWord::new("REHEARSAL").unwrap();
    assert_eq!(keywords(&mut lia, KeywordChange::Add(duplicate)), saved);
    assert!(keywords(&mut bia, KeywordChange::Inspect).is_empty());
    let rules = raw.get("/pushrules/");
    let rule = rules["global"]["content"]
        .as_array()
        .unwrap()
        .iter()
        .find(|rule| {
            rule["rule_id"].as_str().is_some_and(|s| s.starts_with("io.github.ctrespoo.salve.keyword."))
        })
        .unwrap();
    assert_eq!(rule["pattern"], "rehearsal");
    assert!(!rule["rule_id"].as_str().unwrap().contains("rehearsal"));
    assert!(keywords(&mut lia, KeywordChange::Remove(word.clone())).is_empty());
    assert_eq!(raw.get(external)["pattern"], "rehearsal");
    support::request("DELETE", external, &raw.token, &serde_json::Value::Null);
    assert_eq!(keywords(&mut lia, KeywordChange::Add(word.clone())), saved);
    say(&mut bia, &room, "rehearsals of the band");
    let other = see(&mut lia, &room, "rehearsals of the band").event.unwrap();
    say(&mut bia, &room, "The REHEARSAL starts at nine");
    let hit = see(&mut lia, &room, "The REHEARSAL starts at nine").event.unwrap();
    lia.wait("highlight the keyword after local decryption", |s| {
        s.notifications.iter().any(|n| n.event == hit && n.mention).then_some(())
    });
    assert!(!lia.state.notifications.iter().any(|n| n.event == other && n.mention));
    assert!(keywords(&mut lia, KeywordChange::Remove(word)).is_empty());
    lia.ok(Command::SetNotifications { room: room.clone(), mode: NotifyMode::All });
    lia.wait("alert on all", |s| (s.room(&room)?.notify == NotifyMode::All).then_some(()));
    say(&mut bia, &room, "Rehearsal on Sunday");
    let later = see(&mut lia, &room, "Rehearsal on Sunday").event.unwrap();
    lia.wait("ordinary alert after removal", |s| {
        s.notifications.iter().any(|n| n.event == later).then_some(())
    });
    assert!(!lia.state.notifications.iter().any(|n| n.event == later && n.mention));
    lia.assert_one_reply_each();
    bia.assert_one_reply_each();
}
