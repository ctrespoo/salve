//! One received voice note per window. Media requests can finish out of order.
use super::*;

pub(super) struct Track {
    room: RoomId,
    event: Option<EventId>,
    sender: Person,
    media: Arc<Media>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Stage {
    Loading,
    Playing,
    Paused,
}

impl Stage {
    pub fn control(self, t: &'static Texts) -> (&'static str, &'static str) {
        match self {
            Self::Loading => ("x", t.cancel),
            Self::Playing => ("pause", t.pause),
            Self::Paused => ("play", t.play),
        }
    }
}

pub(super) struct Clip {
    track: Rc<Track>,
    stage: Stage,
    position: u64,
}

impl Track {
    pub fn new(room: &RoomId, event: Option<&EventId>, sender: &Person, media: Arc<Media>) -> Rc<Self> {
        Rc::new(Self { room: room.clone(), event: event.cloned(), sender: sender.clone(), media })
    }

    fn same(&self, other: &Self) -> bool {
        self.room == other.room && self.event == other.event && self.media.id == other.media.id
    }
}

impl Salve {
    pub(super) fn voice_status(&self, track: &Track) -> (Stage, u64) {
        self.desk
            .clip
            .as_ref()
            .filter(|clip| clip.track.same(track))
            .map_or((Stage::Paused, 0), |clip| (clip.stage, clip.position))
    }

    pub(super) fn stop_playback(&mut self) {
        self.desk.clip = None;
        self.requests.cancel_playback();
        self.platform.player().stop();
    }

    pub(super) fn interrupt_playback(&mut self) {
        self.requests.cancel_playback();
        if let Some(clip) = &mut self.desk.clip {
            if clip.stage == Stage::Loading {
                self.desk.clip = None;
            } else {
                clip.stage = Stage::Paused;
            }
        }
        self.platform.player().pause();
    }

    pub(super) fn control_voice(&mut self, track: &Rc<Track>, seek: Option<u64>) {
        if let Some(clip) = &self.desk.clip
            && clip.track.same(track)
            && seek.is_none()
        {
            match clip.stage {
                Stage::Loading => self.stop_playback(),
                Stage::Playing => self.interrupt_playback(),
                Stage::Paused => {
                    self.cancel_mic_request();
                    self.pause_recording();
                    self.platform.player().resume();
                    self.update_playback();
                }
            }
            return;
        }
        self.cancel_mic_request();
        self.pause_recording();
        self.stop_playback();
        self.desk.clip =
            Some(Clip { track: Rc::clone(track), stage: Stage::Loading, position: seek.unwrap_or_default() });
        self.request(Command::LoadMedia(track.media.id.clone()), Pending::Listen)
    }

    pub(super) fn open_video(&mut self, file: &Media) {
        self.cancel_mic_request();
        self.pause_recording();
        self.stop_playback();
        self.request(Command::LoadMedia(file.id.clone()), Pending::Video(file.clone()))
    }

    pub(super) fn start_playback(&mut self, bytes: Arc<[u8]>) {
        let Some(clip) = &mut self.desk.clip else { return };
        if clip.stage != Stage::Loading {
            return;
        }
        let player = self.platform.player();
        let file = &clip.track.media;
        player.set_speed(audio::SPEEDS[self.desk.speed]);
        player.play_audio(file.id.as_str(), &file.mime, bytes, clip.position);
        clip.stage = Stage::Playing;
        self.update_playback();
    }

    // Read the platform once per tick, independent of the number of visible voice messages.
    pub(super) fn update_playback(&mut self) -> bool {
        let Some(clip) = &mut self.desk.clip else { return false };
        if clip.stage == Stage::Loading {
            return false;
        }
        let status =
            self.platform.player().status().filter(|s| s.id.as_ref() == clip.track.media.id.as_str());
        match status {
            Some(PlayerStatus { state: PlayerState::Ended, .. }) => self.stop_playback(),
            Some(PlayerStatus { state: PlayerState::Playing, position_ms, .. }) => {
                clip.position = position_ms;
                clip.stage = Stage::Playing;
            }
            Some(PlayerStatus { state: PlayerState::Paused, position_ms, .. }) => {
                let changed = clip.stage != Stage::Paused || clip.position != position_ms;
                clip.position = position_ms;
                clip.stage = Stage::Paused;
                return changed;
            }
            None | Some(PlayerStatus { state: PlayerState::Failed, .. }) => {
                self.stop_playback();
                self.error = Some(FailureKind::PlaybackFailed);
            }
        }
        true
    }

    pub(super) fn validate_playback(&mut self, timeline: Option<&Timeline>) {
        let Some(clip) = &self.desk.clip else { return };
        let track = &clip.track;
        let deleted = timeline.filter(|t| t.room == track.room && track.event.is_some()).is_some_and(|t| {
            t.items.iter().any(|item| {
                matches!(item,
                TimelineItem::Message(m) if m.event == track.event && matches!(m.body, Body::Deleted))
            })
        });
        if deleted
            || self.room(&track.room).is_none_or(|r| r.membership != Membership::Joined)
            || self.desk.ignored.iter().any(|person| person.id == track.sender.id)
        {
            self.stop_playback();
        }
    }

    pub(super) fn speed_control(&self, id: impl Into<SharedString>) -> Button {
        self.hit(id, self.t.speed, |s, _, _| {
            s.desk.speed = (s.desk.speed + 1) % audio::SPEEDS.len();
            s.platform.player().set_speed(audio::SPEEDS[s.desk.speed]);
            s.save_preference("voice_speed", &s.desk.speed.to_string())
        })
        .px_1()
        .child(bold(["1×", "1.5×", "2×"][self.desk.speed], 12., self.p.accent))
    }

    pub(super) fn playback_bar(&self) -> Option<Div> {
        let clip = self.desk.clip.as_ref()?;
        let track = &clip.track;
        if self.dialog.is_some()
            || (self.chat_visible()
                && self.chat.as_ref() == Some(&track.room)
                && !self.desk.scrolled
                && self.desk.pane.is_none())
        {
            return None;
        }
        let p = self.p;
        let t = self.t;
        let (icon, text) = clip.stage.control(t);
        let play = Rc::clone(track);
        let source = Rc::clone(track);
        let title = self.name(&track.room);
        let name = if title == track.sender.name.as_ref() {
            title.to_string()
        } else {
            format!("{} · {title}", track.sender.name)
        };
        let time = if clip.stage == Stage::Loading {
            t.loading.to_owned()
        } else if let Some(total) = track.media.duration_ms {
            format!("{} / {}", chat::duration(clip.position), chat::duration(total))
        } else {
            chat::duration(clip.position)
        };
        Some(
            center()
                .w_full()
                .flex_none()
                .py_1()
                .px_2()
                .bg(rgb(p.side))
                .border_b_1()
                .border_color(rgb(p.line))
                .child(
                    row()
                        .w_full()
                        .max_w(px(620.))
                        .gap_2()
                        .child(
                            self.tinted_tool(icon, text, INK, move |s, _, _| s.control_voice(&play, None))
                                .id("voice-control")
                                .bg(rgb(SUN))
                                .rounded_full(),
                        )
                        .child(
                            self.hit("voice-source", t.go_to, move |s, w, cx| {
                                s.choose_destination(source.room.clone(), w, cx);
                                if let Some(event) = &source.event {
                                    s.jump(event.clone());
                                }
                            })
                            .min_w_0()
                            .flex_1()
                            .gap_2()
                            .child(
                                fill()
                                    .gap_0()
                                    .child(bold(name, 14., p.fg).truncate())
                                    .child(label(time, 12., p.sub).truncate()),
                            ),
                        )
                        .child(self.speed_control("voice-speed").size(px(40.)))
                        .child(
                            self.tool("x", t.stop_playback, |s, _, _| s.stop_playback()).id("voice-close"),
                        ),
                ),
        )
    }
}
