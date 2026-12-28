//! Real Matrix stickers, media encryption and image-pack availability.
#![cfg(windows)]
mod support;

use salve_api::*;
use serde_json::json;
use std::{io::Cursor, sync::Arc};
use support::{Device, Raw, register, request, say, see};

fn picture() -> StickerSource {
    let mut bytes = Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(600, 300).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    let mut data = bytes.into_inner();
    data.extend_from_slice(b"private metadata");
    StickerSource::Image {
        file: Upload { file_name: "secret.png".into(), mime: "image/png".into(), bytes: data.into() },
        description: "Sunrise".into(),
    }
}

fn sticker(device: &mut Device, room: &RoomId) -> (EventId, Media, Option<Reply>) {
    device.wait("sticker event", |s| {
        s.messages(room).find_map(|msg| {
            let Body::Sticker(media) = &msg.body else { return None };
            Some((msg.event.clone()?, media.clone(), msg.reply_to.clone()))
        })
    })
}

fn pack(device: &mut Device, room: &RoomId, expected: impl Fn(&[StickerPack]) -> bool) -> Arc<[StickerPack]> {
    for _ in 0..50 {
        let Outcome::StickerPacks(packs) = device.ok(Command::LoadStickerPacks(room.clone())) else {
            panic!("packs")
        };
        if expected(&packs) {
            return packs;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    panic!("expected sticker pack state did not arrive");
}

#[test]
#[ignore = "requires infra/dev"]
fn private_sticker_reply_encrypts_the_event_and_the_image() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let name = format!("sticker{tag}");
    let (mut owner, _) = register("sticker-1", &name);
    let (mut guest, other) = register("sticker-2", &format!("peers{tag}"));
    let room = owner.room(Command::StartDirect(other.user_id));
    guest.wait("invite", |s| s.room(&room).map(|_| ()));
    guest.ok(Command::Join(room.clone()));
    for client in [&mut guest, &mut owner] {
        client.wait("joined", |s| (s.room(&room)?.member_count == 2).then_some(()));
        client.ok(Command::OpenTimeline(room.clone()));
    }
    say(&mut guest, &room, "Morning!");
    let root = see(&mut owner, &room, "Morning!").event.unwrap();
    owner.ok(Command::SendSticker { room: room.clone(), source: picture(), reply_to: Some(root.clone()) });
    let (event, media, reply) = sticker(&mut guest, &room);
    assert_eq!(reply.map(|r| r.event), Some(root));
    assert_eq!(media.file_name.as_ref(), "sticker.png");
    assert_eq!(media.caption.as_deref(), Some("Sunrise"));
    assert_eq!((media.width, media.height), (Some(256), Some(128)));
    let Outcome::Media(file) = guest.ok(Command::LoadMedia(media.id.clone())) else { panic!("image") };
    let image = image::load_from_memory(&file).unwrap();
    assert_eq!((image.width(), image.height()), (512, 256));
    assert!(!file.ends_with(b"private metadata"));
    let raw = Raw::login(&name);
    let received = raw.get(&format!("/rooms/{room}/event/{event}"));
    assert_eq!(received["type"], "m.room.encrypted");
    let path = media.id.as_str().strip_prefix("f:mxc://").unwrap();
    let url = format!("http://{}/_matrix/client/v1/media/download/{path}", support::server());
    let download = std::process::Command::new("curl")
        .args(["-fsS", &url, "-H", &format!("Authorization: Bearer {}", raw.token)])
        .output()
        .unwrap();
    assert!(download.status.success());
    assert_eq!(file.len(), download.stdout.len());
    assert!(image::load_from_memory(&download.stdout).is_err());
    let original = owner.wait("sticker to forward", |state| {
        state.messages(&room).find(|m| m.event.as_ref() == Some(&event)).map(|m| m.id.clone())
    });
    let space =
        owner.room(Command::CreateCommunity { name: "Relay".into(), avatar: None, default_channels: None });
    let channel = owner.room(Command::CreateChannel {
        community: space,
        category: None,
        name: "Good morning".into(),
        kind: ChannelKind::Text,
        access: Access::Community,
    });
    owner.ok(Command::Forward { from: room, messages: vec![original], to: vec![channel.clone()] });
    owner.ok(Command::OpenTimeline(channel.clone()));
    let (forwarded, picture, relation) = sticker(&mut owner, &channel);
    assert!(relation.is_none());
    assert_ne!(picture.id, media.id);
    let clear = raw.get(&format!("/rooms/{channel}/event/{forwarded}"));
    assert_eq!(clear["type"], "m.sticker");
    let content = &clear["content"];
    assert_eq!(content["body"], "Sunrise");
    assert!(content["url"].as_str().unwrap().starts_with("mxc://"));
    assert!(content.get("file").is_none());
    assert!(content.get("m.relates_to").is_none());
    assert!(matches!(owner.ok(Command::LoadMedia(picture.id)), Outcome::Media(bytes) if file==bytes));
    guest.assert_one_reply_each();
    owner.assert_one_reply_each();
}

#[test]
#[ignore = "requires infra/dev"]
fn discover_share_and_disable_room_stickers_without_sending_a_replaced_image() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let name = format!("packs{tag}");
    let (mut user, _) = register("packs", &name);
    let raw = Raw::login(&name);
    let space =
        user.room(Command::CreateCommunity { name: "Stickers".into(), avatar: None, default_channels: None });
    let room = user.room(Command::CreateChannel {
        community: space.clone(),
        category: None,
        name: "Art".into(),
        kind: ChannelKind::Text,
        access: Access::Community,
    });
    let notes = user.room(Command::CreateGroup { name: "Elsewhere".into(), avatar: None, invite: vec![] });
    user.ok(Command::OpenTimeline(room.clone()));
    user.ok(Command::SendSticker { room: room.clone(), source: picture(), reply_to: None });
    let (event, _, _) = sticker(&mut user, &room);
    let received = raw.get(&format!("/rooms/{room}/event/{event}"));
    assert_eq!(received["type"], "m.sticker");
    let image = &received["content"];
    assert_eq!(image["body"], "Sunrise");
    assert_eq!(image["info"]["mimetype"], "image/png");
    assert!(image["url"].as_str().unwrap().starts_with("mxc://"));
    let publish = |id: &RoomId, key: &str, usage: &str, url: &serde_json::Value| {
        let path = format!("/rooms/{id}/state/m.room.image_pack/{key}");
        let content = json!({"pack":{"display_name":key, "usage":[usage], "attribution":"Salve"},
            "images":{"sunrise":{"body":"Morning", "url":url, "info":image["info"]}}});
        assert!(request("PUT", &path, &raw.token, &content)["event_id"].is_string());
    };
    publish(&room, "sun", "sticker", &image["url"]);
    publish(&room, "emotes", "emoticon", &image["url"]);
    publish(&space, "club", "sticker", &image["url"]);
    let available = pack(&mut user, &room, |items| items.len() == 2 && items[1].id.room == space);
    assert_eq!(available[0].title.as_deref(), Some("sun"));
    let pack_id = available[0].id.clone();
    let select = available[0].items[0].clone();
    assert_eq!(select.description.as_ref(), "Morning");
    assert!(
        matches!(user.ok(Command::LoadMedia(select.preview.clone())), Outcome::Media(bytes) if !bytes.is_empty())
    );
    let choose =
        |enabled| Command::SetStickerPackEnabled { room: room.clone(), pack: pack_id.clone(), enabled };
    let send = || Command::SendSticker {
        room: notes.clone(),
        source: StickerSource::Pack { pack: pack_id.clone(), item: select.clone() },
        reply_to: None,
    };
    user.ok(Command::OpenTimeline(notes.clone()));
    assert_eq!(user.call(send()).unwrap_err().kind, FailureKind::InvalidSticker);
    user.ok(choose(true));
    pack(&mut user, &notes, |items| items.len() == 1 && items[0].enabled_globally);
    user.ok(send());
    let (_, sent, _) = sticker(&mut user, &notes);
    assert_eq!(sent.caption.as_deref(), Some("Morning"));
    publish(&room, "sun", "sticker", &json!("mxc://example.org/changed"));
    pack(&mut user, &notes, |items| items.len() == 1 && items[0].items[0].preview != select.preview);
    assert_eq!(user.call(send()).unwrap_err().kind, FailureKind::InvalidSticker);
    user.ok(choose(false));
    pack(&mut user, &notes, |items| items.is_empty());
    user.assert_one_reply_each();
}
