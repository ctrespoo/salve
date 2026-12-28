//! Contact changes on several devices without creating rooms or issuing invitations.
#![cfg(windows)]
mod support;

use salve_api::*;
use serde_json::json;
use support::{Device, PASSWORD, Raw, data_dir, register, request, server};

fn save(user: &UserId, saved: bool) -> Command {
    Command::SetContact { user: user.clone(), saved }
}

#[test]
#[ignore = "requires infra/dev"]
fn private_contacts_follow_the_account_and_preserve_unknown_schemas() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let username = format!("addressbook{tag}");
    let (mut first, owner) = register("addressbook", &username);
    let (mut guest, friend) = register("contact", &format!("visitor{tag}"));
    let id = friend.user_id;
    let other = UserId::new("@other:example.org");
    let Outcome::People(found) = first.ok(Command::FindPeople { query: id.as_str().into() }) else {
        panic!("expected people")
    };
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, id);
    assert_eq!(first.call(save(&owner.user_id, true)).unwrap_err().kind, FailureKind::PermissionDenied);
    assert!(first.call(save(&UserId::new("invalid"), true)).is_err());

    let both = [&id, &other].map(|contact| first.send(save(contact, true)));
    for req in both {
        first.result(req).expect("save");
    }
    first.wait("consecutive saves", |s| {
        (s.contacts.len() == 2 && s.contacts.contains(&id) && s.contacts.contains(&other)).then_some(())
    });

    let mut second = Device::start("contacts-second", &data_dir("contacts-second"));
    second.ok(Command::SignInWithPassword {
        server: server(),
        user: username.as_str().into(),
        password: Secret::new(PASSWORD),
    });
    assert_eq!(second.signed_in().user_id, owner.user_id);
    second.online();
    second.wait("restore contacts", |s| (s.contacts == first.state.contacts).then_some(()));
    second.ok(save(&other, false));
    first.wait("remove from another device", |s| (s.contacts == std::slice::from_ref(&id)).then_some(()));
    first.ok(save(&id, true));
    let raw = Raw::login(&username);
    let path = format!("/user/{}/account_data/io.github.ctrespoo.salve.contacts", raw.user);
    assert_eq!(raw.get(&path), json!({"users": [id.as_str()]}));
    first.ok(Command::SetIgnored { user: id.clone(), ignored: true });
    first.ok(save(&id, false));
    second.wait("list empty on second device", |s| s.contacts.is_empty().then_some(()));
    assert_eq!(first.call(save(&id, true)).unwrap_err().kind, FailureKind::PermissionDenied);
    first.ok(Command::SetIgnored { user: id.clone(), ignored: false });
    first.ok(save(&id, true));
    second.wait("unignored account saved again", |s| (s.contacts == std::slice::from_ref(&id)).then_some(()));
    let newer = json!({"users": [id.as_str()], "new_field": "preserve me"});
    request("PUT", &path, &raw.token, &newer);
    assert!(first.call(save(&other, true)).is_err());
    assert_eq!(raw.get(&path), newer);
    assert!(first.state.rooms.is_empty());
    guest.assert_one_reply_each();
    assert!(guest.state.rooms.is_empty());
    assert!(guest.state.contacts.is_empty());
    assert!(guest.state.notifications.is_empty());
    second.assert_one_reply_each();
    first.assert_one_reply_each();
}
