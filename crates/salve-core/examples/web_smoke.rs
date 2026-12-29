//! Browser smoke test of the core through `salve-api`. See `tests/web/smoke.mjs`.

#[cfg(target_family = "wasm")]
#[path = "../tests/support/art.rs"]
mod art;

#[cfg(target_family = "wasm")]
mod smoke {
    use futures_util::StreamExt;
    use matrix_sdk_common::timeout::timeout;
    use salve_api::*;
    use salve_core::{BrowserSecrets, Config, OAuthRedirect};
    use std::{cell::RefCell, sync::Arc, time::Duration};
    use wasm_bindgen::prelude::*;

    const PASSWORD: &str = "Test-password-123";

    #[derive(Default)]
    struct State {
        session: Option<SessionState>,
        connection: Option<Connection>,
        rooms: Vec<Arc<Room>>,
        timeline: Option<Arc<Timeline>>,
        members: Option<Arc<[Member]>>,
        communities: Arc<[Arc<Community>]>,
        recognition: Option<(CommunityMember, Arc<Recognition>)>,
        signals: Arc<[ContactSignal]>,
        own: Option<OwnPresence>,
        finished: Vec<(RequestId, Result<Outcome, Failure>)>,
    }

    struct Device {
        connected: Connected,
        state: State,
        next: u64,
    }

    thread_local! {
        /// The core lives as long as the page.
        static KEEP: RefCell<Option<Device>> = const { RefCell::new(None) };
    }

    fn log(text: &str) {
        web_sys::console::log_1(&text.into());
    }

    impl Device {
        fn start() -> Result<Self, String> {
            let origin =
                web_sys::window().and_then(|window| window.location().origin().ok()).ok_or("no origin")?;
            let parse = |path: &str| format!("{origin}{path}").parse().map_err(|_| "Invalid URL".to_owned());
            let config = Config {
                app_name: "Salve (Web test)".into(),
                client_uri: parse("/")?,
                device_name: "Salve Web fixture".into(),
                data_dir: "salve-smoke".into(),
                secrets: Arc::new(BrowserSecrets),
                redirect: OAuthRedirect::Page(parse("/oauth.html")?),
                privacy: Default::default(),
                calls: None,
            };
            Ok(Self { connected: salve_core::start(config), state: State::default(), next: 0 })
        }

        async fn wait<T>(
            &mut self,
            what: &str,
            mut ready: impl FnMut(&State) -> Option<T>,
        ) -> Result<T, String> {
            loop {
                if let Some(value) = ready(&self.state) {
                    return Ok(value);
                }
                let event = timeout(self.connected.events.next(), Duration::from_secs(90))
                    .await
                    .map_err(|_| format!("timed out waiting for {what}"))?
                    .ok_or("the core stopped")?;
                let state = &mut self.state;
                match event {
                    Event::Session(session) => {
                        if let SessionState::WaitingBrowser { url } = &session {
                            log(&format!("AUTH-URL {url}"));
                        }
                        state.session = Some(session);
                    }
                    Event::Connection(connection) => state.connection = Some(connection),
                    Event::Rooms(rooms) => state.rooms = rooms.to_vec(),
                    Event::Timeline(timeline) => state.timeline = Some(timeline),
                    Event::Members { members, .. } => state.members = Some(members),
                    Event::Communities(communities) => state.communities = communities,
                    Event::Recognition { member, value } => state.recognition = value.map(|v| (member, v)),
                    Event::ContactSignals(signals) => state.signals = signals,
                    Event::OwnPresence(own) => state.own = Some(own),
                    Event::Finished { request, result } => state.finished.push((request, result)),
                    _ => {}
                }
            }
        }

        async fn ok(&mut self, command: Command) -> Result<Outcome, String> {
            self.next += 1;
            let request = RequestId(self.next);
            let description = format!("{command:?}");
            self.connected.backend.send(request, command);
            self.wait(&description, |state| {
                state.finished.iter().find(|(id, _)| *id == request).map(|(_, r)| r.clone())
            })
            .await?
            .map_err(|failure| format!("{description}: {failure}"))
        }

        async fn signed_in(&mut self) -> Result<Account, String> {
            let account = self
                .wait("account", |state| match &state.session {
                    Some(SessionState::SignedIn(account)) => Some(account.clone()),
                    _ => None,
                })
                .await?;
            self.wait("connection", |state| (state.connection == Some(Connection::Online)).then_some(()))
                .await?;
            Ok(account)
        }

        async fn see(&mut self, text: &str) -> Result<(), String> {
            self.wait(&format!("message {text:?}"), |state| {
                state.timeline.as_ref()?.items.iter().find_map(|item| match item {
                    TimelineItem::Message(message) => (message.body == Body::Text(text.into())).then_some(()),
                    _ => None,
                })
            })
            .await
        }

        async fn room(&mut self, name: &str) -> Result<RoomId, String> {
            self.wait(&format!("room {name}"), |state| {
                state.rooms.iter().find(|room| &*room.name == name).map(|room| room.id.clone())
            })
            .await
        }

        /// After accepting, the invitee sees both users in the member list.
        async fn both_members(&mut self, room: &RoomId) -> Result<(), String> {
            self.state.members = None;
            self.ok(Command::WatchMembers(room.clone())).await?;
            self.wait("both members", |state| {
                let members = state.members.as_ref()?;
                let joined = members.iter().filter(|member| member.state == MemberState::Joined);
                (joined.count() == 2).then_some(())
            })
            .await
        }

        async fn recognition(&mut self, ready: impl Fn(&Recognition) -> bool) -> Result<(), String> {
            self.wait("verified community identity", |s| ready(&s.recognition.as_ref()?.1).then_some(()))
                .await
        }

        async fn issue(&mut self, change: RecognitionChange) -> Result<(), String> {
            let (member, expected) = self.state.recognition.take().ok_or("missing authority")?;
            self.ok(Command::UpdateRecognition { member, expected, change }).await?;
            Ok(())
        }

        async fn register(&mut self, server: &str, user: &str) -> Result<Account, String> {
            self.ok(Command::Register {
                server: server.into(),
                user: user.into(),
                password: Secret::new(PASSWORD),
                token: None,
            })
            .await?;
            self.signed_in().await
        }
    }

    async fn role(device: &mut Device, role: &str, server: &str, arg: &str) -> Result<String, String> {
        match role {
            "profile-art" if server == "127.0.0.1:18018" => {
                device.register(server, arg).await?;
                if device.ok(Command::LoadProfileStyle).await? != Outcome::ProfileStyle(None) {
                    return Err("expected local profile".into());
                }
                let slot = ProfileSlot::AvatarGif;
                let Outcome::ProfileUpload { id, .. } =
                    device.ok(Command::UploadProfileImage { slot, file: super::art::gif() }).await?
                else {
                    return Err("missing reference".into());
                };
                let Outcome::ProfileFrames(frames) =
                    device.ok(Command::LoadProfileImage { slot, id: id.clone() }).await?
                else {
                    return Err("missing image".into());
                };
                if frames.len() != 2 {
                    return Err("expected two frames".into());
                }
                let style =
                    ProfileStyle { avatar_gif: Some(id.clone()), gradient: true, ..Default::default() };
                device.ok(Command::SetDeviceStyle(style)).await?;
                for id in super::art::rejected(&id) {
                    if device.ok(Command::LoadProfileImage { slot, id }).await.is_ok() {
                        return Err("unsafe profile media accepted".into());
                    }
                }
                Ok("GIF, provider fallback and rejected media".into())
            }
            "profile-restored" if server == "127.0.0.1:18018" => {
                let account = device.signed_in().await?;
                let Outcome::DeviceStyle(style) = device.ok(Command::LoadDeviceStyle).await? else {
                    return Err("missing local style".into());
                };
                if !style.gradient || style.avatar_gif.is_none() {
                    return Err("local style lost".into());
                }
                Ok(account.user_id.to_string())
            }
            "profile-chat" if server == "127.0.0.1:18018" => {
                let (user, peer) = arg.split_once(',').ok_or("expected local test accounts")?;
                let account = device.register(server, user).await?;
                let peer = UserId::new(peer);
                let Outcome::Room(room) = device.ok(Command::StartDirect(peer.clone())).await? else {
                    return Err("missing chat".into());
                };
                device.ok(Command::SetContact { user: peer, saved: true }).await?;
                Ok(format!("{},{}", account.user_id, room))
            }
            "profile-accept" if server == "127.0.0.1:18018" => {
                let (user, room) = arg.split_once(',').ok_or("expected local invitation")?;
                let room = RoomId::new(room);
                device
                    .wait("direct invitation", |s| s.rooms.iter().find(|r| r.id == room).map(|_| ()))
                    .await?;
                device.ok(Command::Join(room.clone())).await?;
                device
                    .wait("joining", |s| {
                        s.rooms.iter().find(|r| r.id == room && r.member_count == 2).map(|_| ())
                    })
                    .await?;
                device.ok(Command::OpenTimeline(room)).await?;
                device.ok(Command::SetContact { user: UserId::new(user), saved: true }).await?;
                let _ = device.ok(Command::SetPresence { mode: Availability::Busy, status: None }).await;
                device
                    .wait("manual choice", |s| (s.own.as_ref()?.mode == Availability::Busy).then_some(()))
                    .await?;
                device.ok(Command::SetSocialSharing(SocialSharing { presence: true, profile: true })).await?;
                device.ok(Command::SocialFocus { foreground: true, targets: Arc::default() }).await?;
                Ok("eligible contact ready".into())
            }
            "profile-space" if server == "127.0.0.1:18018" => {
                let Outcome::Community { id: room, .. } = device
                    .ok(Command::CreateCommunity {
                        name: "Web recognition".into(),
                        avatar: None,
                        default_channels: None,
                    })
                    .await?
                else {
                    return Err("missing Space".into());
                };
                device
                    .wait("created Space", |s| s.communities.iter().find(|r| r.id == room).map(|_| ()))
                    .await?;
                device.ok(Command::Invite { room: room.clone(), users: vec![UserId::new(arg)] }).await?;
                Ok(format!("{arg},{room}"))
            }
            "profile-issue" | "profile-member" if server == "127.0.0.1:18018" => {
                let (user, room) = arg.split_once(',').ok_or("expected community invitation")?;
                let space = RoomId::new(room);
                let admin = role == "profile-issue";
                if !admin {
                    device
                        .wait("Space invitation", |s| {
                            s.communities.iter().find(|r| r.id == space).map(|_| ())
                        })
                        .await?;
                    device.ok(Command::Join(space.clone())).await?;
                }
                device
                    .wait("shared Space", |s| {
                        s.communities
                            .iter()
                            .find(|r| {
                                r.id == space && r.membership == Membership::Joined && r.member_count == 2
                            })
                            .map(|_| ())
                    })
                    .await?;
                device.both_members(&space).await?;
                device.ok(Command::UnwatchMembers(space.clone())).await?;
                let member = CommunityMember { space, user: UserId::new(user) };
                device.ok(Command::WatchRecognition(Some(member))).await?;
                if admin {
                    device.recognition(|v| v.access == RecognitionAccess::Configure).await?;
                    device.issue(RecognitionChange::RestrictToAdmins).await?;
                    device
                        .recognition(|v| {
                            matches!(v.access, RecognitionAccess::Manage { identity: true, badges: true })
                        })
                        .await?;
                    device.issue(RecognitionChange::SetTag(CommunityTag::parse("WEB"))).await?;
                    device.recognition(|v| v.tag.is_some()).await?;
                    device.issue(RecognitionChange::SetBadges([CommunityBadge::Artist].into())).await?;
                }
                device
                    .recognition(|v| {
                        v.tag.as_ref().is_some_and(|tag| tag.as_str() == "WEB")
                            && (admin || v.access == RecognitionAccess::View)
                            && *v.badges == [CommunityBadge::Artist]
                    })
                    .await?;
                Ok(if admin { "badge issued" } else { "badge verified" }.into())
            }
            "profile-revoke" | "profile-revoked" if server == "127.0.0.1:18018" => {
                if role == "profile-revoke" {
                    device.issue(RecognitionChange::SetBadges(Arc::default())).await?;
                }
                device.recognition(|v| v.tag.is_some() && v.badges.is_empty()).await?;
                device.ok(Command::WatchRecognition(None)).await?;
                Ok("revocation observed".into())
            }
            "profile-read" if server == "127.0.0.1:18018" => {
                let (user, room) = arg.split_once(',').ok_or("expected local card")?;
                let room = RoomId::new(room);
                let user = UserId::new(user);
                device
                    .wait("other member", |s| {
                        s.rooms.iter().find(|r| r.id == room && r.member_count == 2).map(|_| ())
                    })
                    .await?;
                device.ok(Command::OpenTimeline(room.clone())).await?;
                device.ok(Command::SetSocialSharing(SocialSharing { presence: true, profile: true })).await?;
                let targets = [SocialTarget { user: user.clone(), room, card: true }].into();
                device.ok(Command::SocialFocus { foreground: true, targets }).await?;
                let id = device
                    .wait("temporary profile and busy signal", |s| {
                        s.signals.iter().find(|v| v.user == user && v.presence == Some(Presence::Busy))?;
                        s.signals
                            .iter()
                            .filter(|v| v.user == user)
                            .find_map(|v| v.style.as_ref()?.avatar_gif.clone())
                    })
                    .await?;
                let Outcome::ProfileFrames(frames) =
                    device.ok(Command::LoadProfileImage { slot: ProfileSlot::AvatarGif, id }).await?
                else {
                    return Err("missing shared GIF".into());
                };
                if frames.len() != 2 {
                    return Err("lost animation".into());
                }
                device.ok(Command::SetIgnored { user, ignored: true }).await?;
                device.wait("clear on block", |s| s.signals.is_empty().then_some(())).await?;
                Ok("encrypted presence, device style, shared media and block".into())
            }
            // `arg` is the invitee’s account name.
            "guest" => {
                let account = device.register(server, arg).await?;
                log(&format!("GUEST {}", account.user_id));
                let room = device.room("Web").await?;
                device.ok(Command::Join(room.clone())).await?;
                device.ok(Command::OpenTimeline(room.clone())).await?;
                device
                    .ok(Command::SendText {
                        room: room.clone(),
                        text: "hi from the guest".into(),
                        mentions: Default::default(),
                        reply_to: None,
                    })
                    .await?;
                device.see("hi from the host").await?;
                device.both_members(&room).await?;
                Ok("guest received".into())
            }
            "other" => {
                device.signed_in().await?;
                device
                    .ok(Command::CreateGroup {
                        name: "Other".into(),
                        avatar: None,
                        invite: vec![UserId::new(arg)],
                    })
                    .await?;
                Ok("second invitation".into())
            }
            "refused" => {
                let room = device.room("Other").await?;
                let error = device
                    .ok(Command::Join(room))
                    .await
                    .err()
                    .ok_or("the join request should have failed")?;
                Ok(format!("entry rejected by the provider with {error}"))
            }
            "kept" => {
                device.signed_in().await?;
                let room = device.room("Other").await?;
                let invited = device
                    .state
                    .rooms
                    .iter()
                    .any(|r| r.id == room && matches!(r.membership, Membership::Invited { .. }));
                if !invited {
                    return Err("the invitation disappeared".into());
                }
                device.ok(Command::Join(room.clone())).await?;
                device.both_members(&room).await?;
                Ok("invitation survived reload and was accepted".into())
            }
            "members" => {
                device.signed_in().await?;
                let room = device.room("Web").await?;
                device.both_members(&room).await?;
                Ok("members after reload".into())
            }
            // `arg` is `account,@invitee:server`.
            "host" => {
                let (user, guest) = arg.split_once(',').ok_or("expected a user and an invitee")?;
                device.register(server, user).await?;
                let Outcome::Room(room) = device
                    .ok(Command::CreateGroup {
                        name: "Web".into(),
                        avatar: None,
                        invite: vec![UserId::new(guest)],
                    })
                    .await?
                else {
                    return Err("no room".into());
                };
                device.wait("group", |s| s.rooms.iter().any(|r| r.id == room).then_some(())).await?;
                device.ok(Command::OpenTimeline(room.clone())).await?;
                device.see("hi from the guest").await?;
                device
                    .ok(Command::SendText {
                        room: room.clone(),
                        text: "hi from the host".into(),
                        mentions: Default::default(),
                        reply_to: None,
                    })
                    .await?;
                device
                    .wait("encryption", |state| {
                        state
                            .rooms
                            .iter()
                            .find(|r| r.id == room)
                            .filter(|r| r.encryption == Encryption::Encrypted)
                            .map(|_| ())
                    })
                    .await?;
                device.see("hi from the host").await?;
                Ok("host sent and received".into())
            }
            "restore" => {
                let account = device.signed_in().await?;
                let room = device.room("Web").await?;
                device.ok(Command::OpenTimeline(room)).await?;
                device.see("hi from the guest").await?;
                device.see("hi from the host").await?;
                Ok(format!("restored {}", account.user_id))
            }
            "locked" => {
                let reason = device
                    .wait("tab lock", |state| match &state.session {
                        Some(SessionState::SignedOut { reason }) => Some(reason.clone()),
                        Some(_) | None => None,
                    })
                    .await?;
                match reason {
                    Some(failure) if failure.kind == FailureKind::OpenInAnotherTab => {
                        Ok("second tab refused".into())
                    }
                    other => Err(format!("expected the lock, got {other:?}")),
                }
            }
            "oauth" => {
                device.ok(Command::SignInWithBrowser { server: server.into(), register: true }).await?;
                let account = device.signed_in().await?;
                device.ok(Command::SignOut).await?;
                Ok(format!("oauth {}", account.user_id))
            }
            other => Err(format!("unknown role {other}")),
        }
    }

    #[wasm_bindgen]
    pub async fn run(name: String, server: String, arg: String) -> Result<String, JsError> {
        console_error_panic_hook::set_once();
        let kept = KEEP.take();
        let mut device = match kept {
            Some(device) => device,
            None => Device::start().map_err(|error| JsError::new(&error))?,
        };
        let result = role(&mut device, &name, &server, &arg).await;
        KEEP.set(Some(device));
        result.map_err(|error| JsError::new(&error))
    }
}
