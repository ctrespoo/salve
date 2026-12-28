//! Call test protocol for `tests/calls/run.mjs`. Read commands one line at a time and write
//! newline-delimited JSON. All interactions with the core go through `salve-api`.

use salve_api::*;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

pub struct Client {
    connected: Connected,
    next: u64,
    server: String,
    call: Option<Arc<Call>>,
    /// Last frame seen for each video.
    frames: HashMap<TrackId, u64>,
    seen: HashSet<MessageId>,
    rooms: String,
    outcomes: String,
}

fn name(call: &Call, track: &TrackId) -> String {
    call.participants
        .iter()
        .find(|p| p.camera.as_ref() == Some(track) || p.share.as_ref().is_some_and(|s| &s.track == track))
        .map(|p| p.person.name.to_string())
        .unwrap_or_default()
}

fn call_json(call: &Call) -> Value {
    let participants: Vec<Value> = call
        .participants
        .iter()
        .map(|p| {
            json!({
                "name": &*p.person.name,
                "device": p.device.as_str(),
                "me": p.me,
                "mic": p.microphone,
                "speaking": p.speaking,
                "deafened": p.deafened,
                "connected": p.connected,
                "camera": p.camera.as_ref().map(TrackId::as_str),
                "undecryptable": p.undecryptable,
                "volume": p.volume_percent,
                "share": p.share.as_ref().map(|s| s.track.as_str()),
                "shareAudio": p.share.as_ref().is_some_and(|s| s.has_audio),
            })
        })
        .collect();
    let share = match &call.share {
        ShareState::Off => "off",
        ShareState::Starting => "starting",
        ShareState::Interrupted => "interrupted",
        ShareState::On { .. } => "on",
    };
    json!({
        "e": "call",
        "room": call.room.as_str(),
        "phase": format!("{:?}", call.phase),
        "encrypted": call.encrypted,
        "mic": call.microphone,
        "deafened": call.deafened,
        "share": share,
        "watching": call.watching.as_ref().map(TrackId::as_str),
        "problem": call.problem.as_ref().map(ToString::to_string),
        "participants": participants,
    })
}

impl Client {
    pub fn new(connected: Connected, server: String) -> Self {
        Self {
            connected,
            next: 0,
            server,
            call: None,
            frames: HashMap::new(),
            seen: HashSet::new(),
            rooms: String::new(),
            outcomes: String::new(),
        }
    }

    fn send(&mut self, command: Command) {
        self.next += 1;
        self.connected.backend.send(RequestId(self.next), command);
    }

    /// Execute a command. Responses arrive in request order as `{"e":"done","id":n}`.
    pub fn command(&mut self, line: &str) {
        let words: Vec<&str> = line.split_whitespace().collect();
        let on = |word: &str| word == "on";
        let room = |id: &str| RoomId::new(id);
        let command = match words.as_slice() {
            ["register", user] => Command::Register {
                server: self.server.as_str().into(),
                user: (*user).into(),
                password: Secret::new("Senha-de-teste-123"),
                token: None,
            },
            ["group", name, invited @ ..] => Command::CreateGroup {
                name: (*name).into(),
                avatar: None,
                invite: invited.iter().map(|user| UserId::new(*user)).collect(),
            },
            ["community", name] => Command::CreateCommunity {
                name: (*name).into(),
                avatar: None,
                default_channels: Some(Default::default()),
            },
            ["dm", user] => Command::StartDirect(UserId::new(*user)),
            ["invite", id, user] => Command::Invite { room: room(id), users: vec![UserId::new(*user)] },
            ["accept", id] => Command::Join(room(id)),
            ["open", id] => Command::OpenTimeline(room(id)),
            ["say", id, text @ ..] => Command::SendText {
                room: room(id),
                text: text.join(" ").into(),
                mentions: Mentions::default(),
                reply_to: None,
            },
            ["call", id, ring, mic, camera] => {
                Command::JoinCall { room: room(id), ring: on(ring), microphone: on(mic), camera: on(camera) }
            }
            ["leave"] => Command::LeaveCall,
            ["signout"] => Command::SignOut,
            ["decline", id] => Command::DeclineCall(room(id)),
            ["mic", value] => Command::SetMicrophone(on(value)),
            ["filters", echo, noise] => Command::SetMicrophoneProcessing(salve_api::MicrophoneProcessing {
                echo_cancellation: on(echo),
                noise_suppression: on(noise),
            }),
            ["talk", id, value] => Command::PushToTalk { room: room(id), pressed: on(value) },
            ["deafen", value] => Command::SetDeafened(on(value)),
            ["volume", user, percent] => Command::SetParticipantVolume {
                user: UserId::new(*user),
                percent: percent.parse().unwrap_or(100),
            },
            ["login", user] => Command::SignInWithPassword {
                server: self.server.as_str().into(),
                user: (*user).into(),
                password: Secret::new("Senha-de-teste-123"),
            },
            ["camera", value] => Command::SetCamera(on(value)),
            ["sources"] => Command::RefreshShareSources,
            ["share", source] => Command::StartShare {
                source: (*source != "-").then(|| ShareSourceId::new(*source)),
                audio: ShareAudio::None,
            },
            ["stopshare"] => Command::StopShare,
            ["watch", who] => {
                let track = self.call.as_ref().and_then(|call| {
                    let participant = call.participants.iter().find(|p| &*p.person.name == *who)?;
                    participant.share.as_ref().map(|share| share.track.clone())
                });
                Command::Watch(track.unwrap_or_else(|| TrackId::new("none")))
            }
            ["unwatch"] => Command::StopWatching,
            _ => return,
        };
        self.send(command);
    }

    /// Collect events since the last call and inspect incoming video frames.
    pub fn poll(&mut self) -> Vec<Value> {
        let mut out = Vec::new();
        while let Ok(event) = self.connected.events.try_recv() {
            match event {
                Event::Finished { request, result } => out.push(match result {
                    Ok(Outcome::Room(room) | Outcome::Community { id: room, .. }) => {
                        json!({"e":"done","id":request.0,"room":room.as_str()})
                    }
                    Ok(_) => json!({"e":"done","id":request.0}),
                    Err(failure) => json!({"e":"done","id":request.0,"error":failure.to_string()}),
                }),
                Event::Session(SessionState::SignedIn(account)) => {
                    out.push(json!({"e":"session","user":account.user_id.as_str(),"device":account.device_id.as_str()}));
                }
                Event::Connection(connection) => {
                    out.push(json!({"e":"connection","state":format!("{connection:?}")}))
                }
                Event::Rooms(rooms) => {
                    let rooms: Vec<Value> = rooms
                        .iter()
                        .map(|room| {
                            let call: Vec<&str> = room
                                .call
                                .iter()
                                .flat_map(|call| call.participants.iter())
                                .map(|member| &*member.person.name)
                                .collect();
                            let invited = matches!(room.membership, Membership::Invited { .. });
                            let sharing: Vec<Option<bool>> = room
                                .call
                                .iter()
                                .flat_map(|call| call.participants.iter())
                                .map(|member| member.sharing)
                                .collect();
                            json!({"id":room.id.as_str(),"name":&*room.name,"invited":invited,"call":call,"sharing":sharing})
                        })
                        .collect();
                    let text = json!(rooms).to_string();
                    if text != self.rooms {
                        self.rooms = text;
                        out.push(json!({"e":"rooms","rooms":rooms}));
                    }
                }
                Event::Timeline(timeline) => {
                    let outcomes: Vec<String> = timeline
                        .items
                        .iter()
                        .filter_map(|item| match item {
                            TimelineItem::Notice { notice: Notice::Call(outcome), .. } => {
                                Some(format!("{outcome:?}"))
                            }
                            _ => None,
                        })
                        .collect();
                    let text = outcomes.join(",");
                    if text != self.outcomes {
                        self.outcomes = text;
                        out.push(json!({"e":"outcomes","list":outcomes}));
                    }
                    for item in timeline.items.iter() {
                        if let TimelineItem::Message(message) = item
                            && let Body::Text(text) = &message.body
                            && self.seen.insert(message.id.clone())
                        {
                            out.push(json!({"e":"message","text":&**text}));
                        }
                    }
                }
                Event::Call(call) => {
                    out.push(call.as_deref().map_or_else(|| json!({"e":"call","room":null}), call_json));
                    self.call = call;
                }
                Event::CallFailed { room, failure } => out.push(json!({
                    "e": "failed",
                    "room": room.as_str(),
                    "failure": failure.to_string(),
                    "kind": format!("{:?}", failure.kind),
                })),
                Event::IncomingCall(ring) => out.push(json!({
                    "e": "incoming",
                    "room": ring.as_ref().map(|ring| ring.room.as_str()),
                    "from": ring.as_ref().map(|ring| &*ring.from.name),
                })),
                Event::SharePicker(SharePicker::Sources(sources)) => {
                    let sources: Vec<Value> = sources
                        .iter()
                        .map(|source| json!({"id":source.id.as_str(),"title":&*source.title}))
                        .collect();
                    out.push(json!({"e":"sources","sources":sources}));
                }
                _ => {}
            }
        }
        self.frames_seen(&mut out);
        out
    }

    fn frames_seen(&mut self, out: &mut Vec<Value>) {
        let video = self.connected.backend.video();
        if video.method() != VideoMethod::Frames {
            return;
        }
        let Some(call) = &self.call else { return };
        let cameras = call.participants.iter().filter_map(|p| p.camera.as_ref()).map(|t| ("camera", t));
        let screens = call.participants.iter().filter_map(|p| p.share.as_ref()).map(|s| ("screen", &s.track));
        let preview = match &call.share {
            ShareState::On { preview, .. } => preview.as_ref().map(|t| ("preview", t)),
            ShareState::Starting | ShareState::Interrupted | ShareState::Off => None,
        };
        for (kind, track) in cameras.chain(screens).chain(preview) {
            let Some(frame) = video.latest_frame(track) else { continue };
            // Reporting every tenth new frame is sufficient for this test.
            let last = self.frames.get(track).copied().unwrap_or(0);
            if frame.sequence == last || (kind != "preview" && frame.sequence < last + 10 && last != 0) {
                continue;
            }
            self.frames.insert(track.clone(), frame.sequence);
            let middle = ((frame.height / 2 * frame.width + frame.width / 2) * 4) as usize;
            let rgb = [frame.bgra[middle + 2], frame.bgra[middle + 1], frame.bgra[middle]];
            let marker = middle + frame.width as usize;
            out.push(json!({
                "e": "frame",
                "who": name(call, track),
                "kind": kind,
                "width": frame.width,
                "height": frame.height,
                "sequence": frame.sequence,
                "marker_blue": frame.bgra.get(marker),
                "rgb": rgb,
            }));
        }
    }
}
