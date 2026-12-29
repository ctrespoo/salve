use super::*;
use matrix_sdk::ruma::{RoomVersionId, room_id, user_id};

fn levels(data: &Value, version: RoomVersionId) -> RoomPowerLevels {
    let rules = version.rules().unwrap();
    let content = RoomPowerLevelsEventContent::deserialize(data).unwrap();
    RoomPowerLevels::new(content.into(), &rules.authorization, [user_id!("@creator:example.org").to_owned()])
}
fn record(kind: &str, key: &str, id: &str, content: Value) -> Record {
    let event =
        json!({"type":kind,"state_key":key,"event_id":id,"sender":"@admin:example.org","content":content});
    Record::parse(&event.to_string(), room_id!("!space:example.org"), kind, key).unwrap()
}
fn authority() -> (RoomPowerLevels, Record) {
    let power = record(
        POWER,
        "",
        "$power",
        json!({
            "events":{(IDENTITY):100,(BADGES):100},"users":{"@admin:example.org":100}
        }),
    );
    (levels(&power.content, RoomVersionId::V11), power)
}

#[test]
fn unrelated_updates_never_refresh_an_open_card() {
    let me = user_id!("@me:example.org");
    let user = user_id!("@member:example.org");
    let issuers = Issuers {
        catalog: Some(user_id!("@designer:example.org").into()),
        identity: Some(user_id!("@issuer:example.org").into()),
        assignment: Some(user_id!("@admin:example.org").into()),
    };
    let affects = |kind: &str, key: &str| {
        let event = Raw::new(&json!({"type":kind,"state_key":key})).unwrap();
        issuers.affected(&event, me, user)
    };
    for kind in ["m.typing", "m.room.message", "m.receipt", "m.room.name"] {
        assert!(!affects(kind, ""));
    }
    for who in [me.as_str(), user.as_str(), "@issuer:example.org", "@admin:example.org"] {
        assert!(affects(MEMBER, who));
    }
    assert!(!affects(MEMBER, "@elsewhere:example.org"));
    assert!(affects(BADGES, CATALOG));
    assert!(affects(MEMBER, "@designer:example.org"));
    assert!(affects(BADGES, "member:@member:example.org"));
    assert!(!affects(BADGES, "member:@elsewhere:example.org"));
    for kind in [POWER, IDENTITY, "m.room.redaction"] {
        assert!(affects(kind, ""));
    }
}

#[test]
fn a_forged_sender_or_stale_policy_never_verifies() {
    let (levels, power) = authority();
    let mut identity = record(IDENTITY, "", "$tag", json!({"v":1,"tag":"RIO","policy":"$power"}));
    assert_eq!(tag(&identity, &levels, &power).unwrap().as_str(), "RIO");
    identity.sender = user_id!("@ordinary:example.org").into();
    assert!(tag(&identity, &levels, &power).is_none());
    identity.sender = user_id!("@admin:example.org").into();
    identity.content["policy"] = json!("$old");
    assert!(tag(&identity, &levels, &power).is_none());
    identity.content = json!({"v":1,"policy":"$power","tag":"<script>"});
    assert!(tag(&identity, &levels, &power).is_none());
    identity.content = json!({"v":1,"policy":"$power","tag":"RIO","sender":"@admin:example.org"});
    assert!(tag(&identity, &levels, &power).is_none());
}

#[test]
fn grant_is_bound_to_membership_catalog_and_identity() {
    let (levels, _) = authority();
    let identity = record(IDENTITY, "", "$tag", json!({}));
    let mut member = record(MEMBER, "@b:example.org", "$join", json!({"membership":"join"}));
    let mut grant = record(
        BADGES,
        "member:@b:example.org",
        "$grant",
        json!({"v":1,"identity":"$tag","membership":"$join","badges":["mentor"]}),
    );
    assert_eq!(&*badges(&grant, &levels, &identity, &member).unwrap(), &[CommunityBadge::Mentor]);
    member.content["membership"] = json!("leave");
    assert!(badges(&grant, &levels, &identity, &member).is_none());
    member.content["membership"] = json!("join");
    for bad in [json!(["moderator"]), json!(["mentor", "mentor"]), json!(["admin"]), json!("artist")] {
        grant.content["badges"] = bad;
        assert!(badges(&grant, &levels, &identity, &member).is_none());
    }
    grant.content["badges"] = json!(["artist"]);
    grant.content["membership"] = json!("$old");
    assert!(badges(&grant, &levels, &identity, &member).is_none());
    grant.content = json!({});
    assert!(badges(&grant, &levels, &identity, &member).is_none());
}

#[test]
fn configuration_preserves_stricter_or_unrelated_permissions_and_privileged_creators() {
    let mut data = json!({"events":{(IDENTITY):150,"m.room.name":41},"invite":60,"unknown":true});
    let weak = levels(&data, RoomVersionId::V12);
    let creator = user_id!("@creator:example.org");
    assert!(!policy(&weak));
    assert_eq!(permissions(&weak, creator), RecognitionAccess::Configure);
    restrict(&mut data, &weak).unwrap();
    assert_eq!(
        data,
        json!({"events":{(IDENTITY):150,(BADGES):100,"m.room.name":41},"invite":60,"unknown":true})
    );
    let strong = levels(&data, RoomVersionId::V12);
    assert!(policy(&strong) && issuer(&strong, IDENTITY, creator));
    assert!(!issuer(&strong, BADGES, user_id!("@ordinary:example.org")));
    data["users_default"] = json!(100);
    assert!(!policy(&levels(&data, RoomVersionId::V12)));
}

#[test]
fn rejects_content_only_state_other_rooms_wrong_keys_and_redaction() {
    let space = room_id!("!space:example.org");
    let mut event = json!({"type":IDENTITY,"state_key":"","event_id":"$tag","sender":"@admin:example.org","content":{"tag":"ABC"}});
    assert!(Record::parse(&event.to_string(), space, BADGES, "").is_err());
    assert!(Record::parse(&event.to_string(), space, IDENTITY, "other").is_err());
    assert!(Record::parse(&event["content"].to_string(), space, IDENTITY, "").is_err());
    event["room_id"] = json!("!other:example.org");
    assert!(Record::parse(&event.to_string(), space, IDENTITY, "").is_err());
    event["room_id"] = json!(space);
    event["unsigned"] = json!({"redacted_because":{}});
    assert!(Record::parse(&event.to_string(), space, IDENTITY, "").is_err());
}
