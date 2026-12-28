//! Browser smoke test of the core through `salve-api`. See `tests/web/smoke.mjs`.
#![cfg_attr(target_family = "wasm", allow(dead_code))]

#[cfg(target_family = "wasm")]
mod smoke {
    use futures_util::StreamExt;
    use matrix_sdk_common::timeout::timeout;
    use salve_api::*;
    use salve_core::{BrowserSecrets, Config, OAuthRedirect};
    use std::{cell::RefCell, sync::Arc, time::Duration};
    use wasm_bindgen::prelude::*;

    const PASSWORD: &str = "Senha-de-teste-123";

    #[derive(Default)]
    struct State {
        session: Option<SessionState>,
        connection: Option<Connection>,
        rooms: Vec<Arc<Room>>,
        timeline: Option<Arc<Timeline>>,
        members: Option<Arc<[Member]>>,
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
                        text: "oi do convidado".into(),
                        mentions: Default::default(),
                        reply_to: None,
                    })
                    .await?;
                device.see("oi do anfitrião").await?;
                device.both_members(&room).await?;
                Ok("guest received".into())
            }
            "other" => {
                device.signed_in().await?;
                device
                    .ok(Command::CreateGroup {
                        name: "Outra".into(),
                        avatar: None,
                        invite: vec![UserId::new(arg)],
                    })
                    .await?;
                Ok("second invitation".into())
            }
            "refused" => {
                let room = device.room("Outra").await?;
                let error = device
                    .ok(Command::Join(room))
                    .await
                    .err()
                    .ok_or("the join request should have failed")?;
                Ok(format!("entry rejected by the provider with {error}"))
            }
            "kept" => {
                device.signed_in().await?;
                let room = device.room("Outra").await?;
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
                device.see("oi do convidado").await?;
                device
                    .ok(Command::SendText {
                        room: room.clone(),
                        text: "oi do anfitrião".into(),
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
                device.see("oi do anfitrião").await?;
                Ok("host sent and received".into())
            }
            "restore" => {
                let account = device.signed_in().await?;
                let room = device.room("Web").await?;
                device.ok(Command::OpenTimeline(room)).await?;
                device.see("oi do convidado").await?;
                device.see("oi do anfitrião").await?;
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
