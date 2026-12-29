//! Community state checks on isolated Synapse. No public Matrix accounts.
#![cfg(windows)]
mod support;
use salve_api::*;
use serde_json::{Value, json};
use std::sync::Arc;
use support::{Device, Raw, now_ms, register, request};

const IDENTITY: &str = "io.github.ctrespoo.salve.community.identity";
const BADGES: &str = "io.github.ctrespoo.salve.community.badges";

#[test]
#[ignore = "requires infra/dev/social.ps1"]
fn state_keys_are_authorized_on_v11_and_v12() {
    assert_eq!(support::server().as_ref(), "127.0.0.1:18018");
    let a = format!("sender{}", now_ms());
    let b = format!("receiver{}", now_ms());
    let (_first, _) = register("issuer", &a);
    let (_second, _) = register("subject", &b);
    let owner = Raw::login(&a);
    let user = Raw::login(&b);
    for version in ["11", "12"] {
        let space = owner.create_room(&json!({
            "room_version":version, "creation_content":{"type":"m.space"},
            "preset":"private_chat","invite":[user.user],
            "power_level_content_override":{"events":{(IDENTITY):100,(BADGES):100,"m.room.power_levels":100}}
        }));
        request("POST", &format!("/join/{space}"), &user.token, &json!({}));
        let put = |actor: &Raw, kind: &str, key: &str| {
            request("PUT", &format!("/rooms/{space}/state/{kind}/{key}"), &actor.token, &json!({"v":1}))
        };
        assert!(put(&owner, IDENTITY, "")["event_id"].is_string());
        assert_eq!(put(&owner, BADGES, &user.user)["errcode"], "M_FORBIDDEN");
        let key = format!("member:{}", user.user);
        assert!(put(&owner, BADGES, &key)["event_id"].is_string());
        assert_eq!(put(&user, BADGES, &key)["errcode"], "M_FORBIDDEN");
        assert_eq!(put(&user, IDENTITY, "")["errcode"], "M_FORBIDDEN");
    }
}

fn watch(device: &mut Device, member: &CommunityMember) {
    device.state.recognition = None;
    device.ok(Command::WatchRecognition(Some(member.clone())));
}

fn card(device: &mut Device, what: &str, ready: impl Fn(&Recognition) -> bool) -> Arc<Recognition> {
    device.wait(what, |s| {
        let value = s.recognition.as_ref()?.1.as_ref()?;
        ready(value).then(|| Arc::clone(value))
    })
}

fn edit(member: &CommunityMember, expected: Arc<Recognition>, change: RecognitionChange) -> Command {
    Command::UpdateRecognition { member: member.clone(), expected, change }
}

fn custom_catalog(
    owner: &mut Device,
    guest: &mut Device,
    target: &CommunityMember,
    initial: Arc<Recognition>,
) {
    let change = |op| RecognitionChange::Catalog(Arc::new(op));
    let design = |name: &str, color| BadgeDesign {
        name: name.into(),
        description: "First members of this Space".into(),
        color,
    };
    let photo = Upload {
        file_name: "badge.png".into(),
        mime: "image/png".into(),
        bytes: include_bytes!("../../../apps/web/static/icons/icon-180.png").as_slice().into(),
    };
    let create = || {
        change(CatalogChange::Save {
            id: None,
            design: design("Founder", BadgeColor::Gold),
            image: BadgeImage::Replace(photo.clone()),
        })
    };
    let viewer = card(guest, "ordinary viewer", |v| v.badges.is_empty());
    assert_eq!(guest.call(edit(target, viewer, create())).unwrap_err().kind, FailureKind::PermissionDenied);
    owner.ok(edit(target, Arc::clone(&initial), create()));
    let added = card(owner, "catalog saved", |v| v.catalog.len() == 1);
    let id = added.catalog[0].id;
    let media = added.catalog[0].image.clone().unwrap();
    assert_eq!(owner.call(edit(target, initial, create())).unwrap_err().kind, FailureKind::SpaceChanged);
    assert!(owner.call(edit(target, Arc::clone(&added), create())).is_err());
    let assign = || RecognitionChange::SetBadges([CommunityBadge::Mentor, CommunityBadge::Custom(id)].into());
    owner.ok(edit(target, added, assign()));
    let shown =
        card(guest, "custom and built-in together", |v| v.badges.len() == 2 && v.custom(id).is_some());
    assert_eq!(shown.catalog[0].image.as_ref(), Some(&media));
    assert!(matches!(guest.ok(Command::LoadMedia(media.clone())), Outcome::Media(data) if !data.is_empty()));
    let current = card(owner, "assignment", |v| v.badges.len() == 2);
    owner.ok(edit(
        target,
        current,
        change(CatalogChange::Save {
            id: Some(id),
            design: design("Veteran", BadgeColor::Green),
            image: BadgeImage::Keep,
        }),
    ));
    let edited = |v: &Recognition| v.custom(id).is_some_and(|item| item.design.name == "Veteran");
    let seen = card(guest, "edit without reassigning", edited);
    assert_eq!(seen.catalog[0].design.color, BadgeColor::Green);
    assert_eq!(seen.catalog[0].image.as_ref(), Some(&media));
    let current = card(owner, "updated", edited);
    owner.ok(edit(target, current, change(CatalogChange::Delete(id))));
    let deleted = |v: &Recognition| v.catalog.is_empty() && *v.badges == [CommunityBadge::Mentor];
    card(guest, "delete preserves unrelated grants", deleted);
    let current = card(owner, "deleted", deleted);
    assert!(owner.call(edit(target, Arc::clone(&current), assign())).is_err());
    owner.ok(edit(target, current, RecognitionChange::SetBadges(Arc::default())));
    card(guest, "cleared", |v| v.badges.is_empty());
}

fn invite(owner: &mut Device, guest: &mut Device, target: &CommunityMember) {
    let space = &target.space;
    owner.ok(Command::Invite { room: space.clone(), users: vec![target.user.clone()] });
    guest.wait("invited", |s| s.community(space).map(|_| ()));
    guest.ok(Command::Join(space.clone()));
    guest.wait("in community", |s| (s.community(space)?.membership == Membership::Joined).then_some(()));
    owner.wait("joined member", |s| (s.community(space)?.member_count == 2).then_some(()));
}

#[test]
#[ignore = "requires infra/dev/social.ps1"]
fn recognition_needs_confirmation_and_tracks_removal_revocation_and_authority() {
    assert_eq!(support::server().as_ref(), "127.0.0.1:18018");
    let a = format!("community{}", now_ms());
    let (mut owner, _) = register("admin", &a);
    let (mut guest, user) = register("member", &format!("recipient{}", now_ms()));
    let raw = Raw::login(&a);
    let space =
        owner.room(Command::CreateCommunity { name: "Team".into(), avatar: None, default_channels: None });
    owner.wait("created space", |s| s.community(&space).map(|_| ()));
    let target = CommunityMember { space: space.clone(), user: user.user_id };
    invite(&mut owner, &mut guest, &target);
    let path = format!("/rooms/{space}/state/m.room.power_levels");
    let mut before = raw.get(&path);
    owner.ok(Command::WatchMembers(space.clone()));
    owner.wait("member list", |s| (s.members.get(&space)?.len() == 2).then_some(()));
    watch(&mut owner, &target);
    let configure = card(&mut owner, "admin choice", |c| c.access == RecognitionAccess::Configure);
    assert!(configure.tag.is_none() && configure.badges.is_empty());
    assert_eq!(before, raw.get(&path));
    owner.ok(edit(&target, configure, RecognitionChange::RestrictToAdmins));
    before["events"][IDENTITY] = json!(100);
    before["events"][BADGES] = json!(100);
    assert_eq!(before, raw.get(&path), "unrelated permissions changed");
    let enabled = card(&mut owner, "enabled", |c| {
        matches!(c.access, RecognitionAccess::Manage { identity: true, badges: true })
    });
    owner.ok(edit(&target, enabled, RecognitionChange::SetTag(CommunityTag::parse("RIO"))));
    let tag = |c: &Recognition| c.tag.as_ref().is_some_and(|t| t.as_str() == "RIO");
    let first = card(&mut owner, "tag", tag);
    watch(&mut guest, &target);
    let guest_view = card(&mut guest, "view only tag", tag);
    assert_eq!(guest_view.access, RecognitionAccess::View);
    let grant = || RecognitionChange::SetBadges([CommunityBadge::Mentor, CommunityBadge::Artist].into());
    assert_eq!(
        guest.call(edit(&target, guest_view, grant())).unwrap_err().kind,
        FailureKind::PermissionDenied
    );
    owner.ok(edit(&target, Arc::clone(&first), grant()));
    let issued = card(&mut owner, "owner sees grant", |c| c.badges.len() == 2);
    card(&mut guest, "member sees grant", |c| c.badges.len() == 2);
    assert_eq!(owner.call(edit(&target, first, grant())).unwrap_err().kind, FailureKind::SpaceChanged);
    owner.ok(edit(&target, issued, RecognitionChange::SetBadges(Arc::default())));
    card(&mut guest, "revoked on other session", |c| tag(c) && c.badges.is_empty());
    let revoked = card(&mut owner, "revoked", |c| tag(c) && c.badges.is_empty());
    custom_catalog(&mut owner, &mut guest, &target, revoked);
    assert_eq!(raw.get(&path), before, "a catalog edit must never change powers");
    let ready = card(&mut owner, "empty catalog", |c| c.catalog.is_empty() && c.badges.is_empty());
    owner.ok(edit(&target, ready, grant()));
    card(&mut guest, "issued again", |c| c.badges.len() == 2);
    guest.ok(Command::Leave(space.clone()));
    guest.wait("lost access", |s| {
        (s.community(&space).is_none() && s.recognition.as_ref()?.1.is_none()).then_some(())
    });
    owner.wait("left member hidden", |s| {
        (s.community(&space)?.member_count == 1 && s.recognition.as_ref()?.1.is_none()).then_some(())
    });
    invite(&mut owner, &mut guest, &target);
    watch(&mut guest, &target);
    card(&mut guest, "rejoin cannot revive a grant", |c| tag(c) && c.badges.is_empty());
    let mut changed = raw.get(&path);
    changed["events"][BADGES] = Value::from(50);
    request("PUT", &path, &raw.token, &changed);
    guest.wait("weakened authority", |s| s.recognition.as_ref()?.1.is_none().then_some(()));
    card(&mut owner, "policy must be restored explicitly", |c| {
        c.tag.is_none() && c.access == RecognitionAccess::Configure
    });
    assert_eq!(raw.get(&path), changed);
    let configure = card(&mut owner, "restore", |c| c.access == RecognitionAccess::Configure);
    owner.ok(edit(&target, configure, RecognitionChange::RestrictToAdmins));
    let enabled = card(&mut owner, "republish tag", |c| {
        matches!(c.access, RecognitionAccess::Manage { identity: true, badges: true })
    });
    owner.ok(edit(&target, enabled, RecognitionChange::SetTag(CommunityTag::parse("RIO"))));
    let stale = card(&mut owner, "unverified catalog", |c| tag(c) && c.catalog_unverified);
    assert!(owner.call(edit(&target, Arc::clone(&stale), grant())).is_err());
    owner.ok(edit(&target, stale, RecognitionChange::ResetCatalog));
    let fresh = card(&mut owner, "verified empty catalog", |c| tag(c) && !c.catalog_unverified);
    assert!(fresh.catalog.is_empty());
    assert!(owner.call(edit(&target, fresh, RecognitionChange::ResetCatalog)).is_err());
    for device in [&mut guest, &mut owner] {
        device.ok(Command::WatchRecognition(None));
    }
}
