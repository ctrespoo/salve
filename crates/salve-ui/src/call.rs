use super::*;
use chat::duration;

#[derive(Default)]
pub(super) enum CallClock {
    #[default]
    Idle,
    Ringing,
    Started(i64),
}

impl CallClock {
    fn update(&mut self, phase: CallPhase, connected_at: Option<i64>, now: i64) {
        match phase {
            CallPhase::Ringing => *self = Self::Ringing,
            CallPhase::Connected => match self {
                // The transport can connect before the other person answers.
                Self::Ringing => *self = Self::Started(now),
                Self::Idle => *self = Self::Started(connected_at.unwrap_or(now)),
                Self::Started(_) => {}
            },
            CallPhase::Connecting | CallPhase::Reconnecting => {}
        }
    }
}
pub(super) fn frame(f: &Frame) -> Option<Arc<RenderImage>> {
    if f.width == 0
        || f.height == 0
        || u64::from(f.width).checked_mul(u64::from(f.height))?.checked_mul(4)? != f.bgra.len() as u64
    {
        return None;
    }
    let data = image::RgbaImage::from_raw(f.width, f.height, f.bgra.to_vec())?;
    Some(Arc::new(RenderImage::new([image::Frame::new(data)])))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CameraStatus {
    Starting,
    Playing,
    Stalled,
}

fn camera_status(ready: bool, last: Option<i64>, now: i64) -> CameraStatus {
    if last.is_some_and(|last| now.saturating_sub(last) >= 8_000) {
        CameraStatus::Stalled
    } else if ready {
        CameraStatus::Playing
    } else {
        CameraStatus::Starting
    }
}

// The Web bridge accepts rectangles. Split just the rounded corners into one-pixel strips.
fn cover_rounded(out: &mut Vec<Rect>, b: Rect, radius: u8) {
    let r = f32::from(radius).min(b.width * 0.5).min(b.height * 0.5).floor();
    for i in 0..r as u8 {
        let y = f32::from(i);
        let dy = r - y - 0.5;
        let inset = r - (r * r - dy * dy).sqrt();
        for offset in [y, b.height - y - 1.] {
            out.push(Rect { x: b.x + inset, y: b.y + offset, width: b.width - 2. * inset, height: 1. });
        }
    }
    if b.height > 2. * r {
        out.push(Rect { y: b.y + r, height: b.height - 2. * r, ..b });
    }
}

pub(super) struct Video {
    output: Rc<dyn VideoOutput>,
    frames: HashMap<TrackId, (u64, Arc<RenderImage>)>,
    last_video: HashMap<TrackId, i64>,
    shown: HashSet<TrackId>,
    next: RefCell<HashSet<TrackId>>,
    covers: Rc<RefCell<Vec<Rect>>>,
}
impl Video {
    pub fn new(output: Rc<dyn VideoOutput>) -> Self {
        Self {
            output,
            frames: HashMap::new(),
            last_video: HashMap::new(),
            shown: HashSet::new(),
            next: RefCell::default(),
            covers: Default::default(),
        }
    }
    pub(super) fn cover(&self) -> impl Fn(Vec<Bounds<gpui_kit::Pixels>>, &mut Window, &mut App) + use<> {
        self.cover_layers(false, 0)
    }
    pub(super) fn rounded_cover(
        &self,
        radius: u8,
    ) -> impl Fn(Vec<Bounds<gpui_kit::Pixels>>, &mut Window, &mut App) + use<> {
        self.cover_layers(false, radius)
    }
    fn cover_layers(
        &self,
        tile: bool,
        radius: u8,
    ) -> impl Fn(Vec<Bounds<gpui_kit::Pixels>>, &mut Window, &mut App) + use<> {
        let covers = self.covers.clone();
        let overlay = self.output.method() == VideoMethod::Overlay;
        move |children, _, _| {
            if !overlay {
                return;
            }
            let skip = if tile { 1 } else { children.len().saturating_sub(1) };
            for b in children.into_iter().skip(skip) {
                cover_rounded(
                    &mut covers.borrow_mut(),
                    Rect {
                        x: b.origin.x.into(),
                        y: b.origin.y.into(),
                        width: b.size.width.into(),
                        height: b.size.height.into(),
                    },
                    radius,
                )
            }
        }
    }
    pub fn changed(&self) -> bool {
        self.output.method() == VideoMethod::Frames
            && self.shown.iter().any(|id| {
                self.output
                    .latest_frame(id)
                    .is_some_and(|f| self.frames.get(id).is_none_or(|v| v.0 != f.sequence))
            })
    }
    pub fn begin(&mut self, now: i64, cx: &mut Cx) {
        self.covers.borrow_mut().clear();
        for track in &self.shown {
            let last = self.last_video.entry(track.clone()).or_insert(now);
            if self.output.method() == VideoMethod::Overlay {
                if self.output.size(track).is_some() {
                    *last = now;
                }
            } else if let Some(f) = self.output.latest_frame(track)
                && self.frames.get(track).is_none_or(|v| v.0 != f.sequence)
                && let Some(img) = frame(&f)
            {
                *last = now;
                if let Some((_, old)) = self.frames.insert(track.clone(), (f.sequence, img)) {
                    cx.drop_image(old, None)
                }
            }
        }
    }
    // Keep watching the track so video returns as soon as a new frame arrives.
    fn camera(&self, track: &TrackId, now: i64) -> CameraStatus {
        let ready = match self.output.method() {
            VideoMethod::Frames => self.frames.contains_key(track),
            VideoMethod::Overlay => self.output.size(track).is_some(),
        };
        let state = camera_status(ready, self.last_video.get(track).copied(), now);
        if state == CameraStatus::Playing {
            return state;
        }
        self.next.borrow_mut().insert(track.clone());
        if self.output.method() == VideoMethod::Overlay {
            hide(&*self.output, track);
        }
        state
    }
    fn view(&self, track: &TrackId, radius: f32, camera: bool) -> Div {
        let mut d = center().size_full().relative().rounded(px(radius)).overflow_hidden().bg(rgb(0x0e0f14));

        self.next.borrow_mut().insert(track.clone());
        if self.output.method() == VideoMethod::Frames {
            if let Some((_, image)) = self.frames.get(track) {
                d = d.child(
                    img(image.clone())
                        .size_full()
                        .object_fit(if camera { ObjectFit::Cover } else { ObjectFit::Contain })
                        .rounded(px(radius)),
                )
            }
        } else {
            let output = self.output.clone();
            let id = track.clone();
            let covers = self.covers.clone();
            d = d.child(
                canvas(
                    move |b, w, _| {
                        let clip = b.intersect(&w.content_mask().bounds);
                        let rect = |b: Bounds<gpui_kit::Pixels>| Rect {
                            x: b.origin.x.into(),
                            y: b.origin.y.into(),
                            width: b.size.width.into(),
                            height: b.size.height.into(),
                        };
                        let mut area = rect(b);
                        let clip = clip.intersect(&b);
                        if let Some((x, y)) = output.size(&id)
                            && x > 0
                            && y > 0
                        {
                            let ratio = if camera {
                                (area.width / x as f32).max(area.height / y as f32)
                            } else {
                                (area.width / x as f32).min(area.height / y as f32)
                            };
                            let (width, height) = (x as f32 * ratio, y as f32 * ratio);
                            area.x += (area.width - width) * 0.5;
                            area.y += (area.height - height) * 0.5;
                            area.width = width;
                            area.height = height;
                        }
                        (output, id, area, rect(clip))
                    },
                    move |_, (output, id, area, clip), _, _| {
                        output.place(&id, Some(area), clip, radius, &covers.borrow())
                    },
                )
                .size_full(),
            )
        }
        d
    }
    pub fn end(&mut self, _w: &Window, cx: &mut Cx) {
        let next = self.next.get_mut();
        for id in self.shown.difference(next) {
            self.last_video.remove(id);
            if self.output.method() == VideoMethod::Overlay {
                hide(&*self.output, id)
            }
            if let Some((_, old)) = self.frames.remove(id) {
                cx.drop_image(old, None)
            }
        }
        std::mem::swap(&mut self.shown, next);
        next.clear();
    }
}
fn hide(output: &dyn VideoOutput, id: &TrackId) {
    output.place(id, None, Rect { x: 0., y: 0., width: 0., height: 0. }, 0., &[])
}
impl Drop for Video {
    fn drop(&mut self) {
        if self.output.method() == VideoMethod::Overlay {
            for id in &self.shown {
                hide(&*self.output, id)
            }
        }
    }
}

// A call failure and local state cleanup can arrive in either order.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum ShareRecovery {
    Interrupted(RoomId),
    Ended(RoomId),
}
impl ShareRecovery {
    fn observe(state: &mut Option<Self>, previous: Option<&Call>, next: Option<&Call>, leaving: bool) {
        if leaving {
            *state = None;
        } else if let Some(call) = next {
            if matches!(call.share, ShareState::Interrupted)
                || (call.phase == CallPhase::Reconnecting && matches!(call.share, ShareState::On { .. }))
            {
                *state = Some(Self::Interrupted(call.room.clone()));
            } else if matches!(call.share, ShareState::Starting | ShareState::On { .. })
                || matches!(state, Some(Self::Interrupted(id) | Self::Ended(id)) if *id != call.room)
            {
                *state = None;
            } else if transport_ready(call) && matches!(state, Some(Self::Interrupted(_))) {
                *state = Some(Self::Ended(call.room.clone()));
            }
        } else if let Some(call) = previous
            && (matches!(call.share, ShareState::On { .. } | ShareState::Interrupted)
                || matches!(state, Some(Self::Interrupted(id)) if *id == call.room))
        {
            *state = Some(Self::Ended(call.room.clone()));
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PeerState {
    Loading,
    Joining,
    Disconnected,
    Present,
}

pub(super) fn peer_state(peer: &Participant, local_connected: bool) -> PeerState {
    if !local_connected {
        PeerState::Loading
    } else if !peer.connected {
        PeerState::Disconnected
    } else if peer.microphone.is_none() {
        PeerState::Joining
    } else {
        PeerState::Present
    }
}

fn sharing(c: &Call) -> bool {
    transport_ready(c) && matches!(c.share, ShareState::On { .. })
}
pub(super) fn transport_ready(c: &Call) -> bool {
    c.phase == CallPhase::Connected && c.participants.first().is_some_and(|me| me.me && me.connected)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VoiceState {
    Connecting,
    Calling,
    Reconnecting,
    OpeningMic,
    MicUnavailable,
    Connected,
}

fn voice_state(c: &Call) -> VoiceState {
    match c.phase {
        CallPhase::Connecting => VoiceState::Connecting,
        CallPhase::Ringing => VoiceState::Calling,
        CallPhase::Reconnecting => VoiceState::Reconnecting,
        CallPhase::Connected if !transport_ready(c) => VoiceState::Connecting,
        CallPhase::Connected
            if c.problem.as_ref().is_some_and(|f| {
                f.kind == FailureKind::MicrophoneDenied
                    || c.microphone
                        && c.participants[0].microphone == Some(false)
                        && matches!(f.kind, FailureKind::DeviceNotFound | FailureKind::Unexpected)
            }) =>
        {
            VoiceState::MicUnavailable
        }
        CallPhase::Connected if !ready(c) => VoiceState::OpeningMic,
        CallPhase::Connected => VoiceState::Connected,
    }
}
/// Both the button and shortcut must retry a failed input on the first press.
/// While a request is still pending, the same action cancels it.
pub(super) fn toggle_microphone(c: &Call) -> Command {
    let failed = voice_state(c) == VoiceState::MicUnavailable
        && c.participants.first().is_some_and(|me| me.microphone != Some(true));
    Command::SetMicrophone(!c.microphone || failed)
}

pub(super) fn ready(c: &Call) -> bool {
    transport_ready(c) && (!c.microphone || c.participants[0].microphone == Some(true))
}
// Several events may arrive between connection and local publication.
fn voice_transition(pending: &mut bool, old: Option<&Call>, new: Option<&Call>) -> (bool, Option<Sound>) {
    let joined = new.is_some_and(ready) && *pending;
    *pending =
        new.is_some_and(|c| !ready(c) && (*pending || c.phase != CallPhase::Connected || old.is_none()));
    if joined { (true, Some(Sound::JoinRoom)) } else { (false, sound_change(old, new)) }
}
fn sound_change(old: Option<&Call>, new: Option<&Call>) -> Option<Sound> {
    match (old, new) {
        (Some(a), Some(b)) => {
            if ready(b) && !ready(a) && a.phase != CallPhase::Connected {
                return Some(Sound::JoinRoom);
            }
            if ready(b) && !ready(a) && a.phase == CallPhase::Connected && b.microphone && !a.deafened {
                return Some(Sound::MicrophoneOn);
            }
            if b.phase == CallPhase::Reconnecting && a.phase != b.phase {
                return Some(Sound::Disconnected);
            }
            if b.deafened != a.deafened {
                return Some(if b.deafened { Sound::Deafened } else { Sound::Undeafened });
            }
            if a.microphone != b.microphone && (!b.microphone || ready(b)) {
                return Some(if b.microphone { Sound::MicrophoneOn } else { Sound::MicrophoneOff });
            }
            if ready(b) && ready(a) && a.participants.len() != b.participants.len() {
                return Some(if a.participants.len() < b.participants.len() {
                    Sound::JoinRoom
                } else {
                    Sound::LeaveRoom
                });
            }
            if !ready(b) {
                return None;
            }
            if sharing(a) != sharing(b) {
                return Some(if sharing(b) { Sound::ShareStarted } else { Sound::ShareEnded });
            }

            let count = |c: &Call| c.participants.iter().filter(|v| v.share.is_some()).count();
            if count(a) != count(b) {
                return Some(if count(b) > count(a) { Sound::ShareStarted } else { Sound::ShareEnded });
            }
            None
        }
        (None, Some(b)) if ready(b) => Some(Sound::JoinRoom),
        (Some(a), None) if ready(a) => Some(Sound::LeaveRoom),
        _ => None,
    }
}
impl Salve {
    pub(super) fn disconnected_sound(&mut self) {
        if !self.desk.disconnected {
            self.desk.disconnected = true;
            self.play(Sound::Disconnected);
        }
    }
    pub(super) fn call_changed(&mut self, next: Option<Arc<Call>>, w: &mut Window, cx: &mut Cx) {
        if next.as_ref().is_none_or(|call| {
            !transport_ready(call)
                || call.deafened
                || self
                    .call
                    .as_ref()
                    .is_none_or(|old| old.room != call.room || old.microphone && !call.microphone)
        }) {
            self.release_talk(None);
        }
        ShareRecovery::observe(
            &mut self.desk.share_recovery,
            self.call.as_deref(),
            next.as_deref(),
            self.desk.leaving.is_some(),
        );
        let old = std::mem::replace(&mut self.call, next);
        if old.as_ref().map(|c| &c.room) != self.call.as_ref().map(|c| &c.room) {
            self.call_clock = CallClock::Idle;
            if self.call.is_some() {
                self.cancel_mic_request();
                self.pause_recording();
                self.interrupt_playback();
            }
        }
        if let Some(call) = &self.call {
            self.desk.failure = None;
            if ready(call) || old.is_none() {
                self.desk.disconnected = false
            }
            if let Some((room, _, microphone, _)) = &mut *self.desk.last_call.borrow_mut()
                && room == &call.room
            {
                *microphone = call.microphone && !self.talk.enabled
            }
            self.desk.leave_at = None;
            if call.phase != CallPhase::Connected || ready(call) {
                self.call_clock.update(call.phase, call.connected_at_ms, self.platform.now_ms());
            }
            if ready(call) && (old.as_deref().is_none_or(|c| !ready(c)) || self.desk.voice_pending) {
                self.desk.ready_until = self.platform.now_ms() + 2400;
            }
            if !ready(call) {
                self.desk.ready_until = 0;
            }
        }
        if let Some(c) = &self.call
            && c.watching.is_none()
            && c.phase == CallPhase::Connected
        {
            if let Some(track) = old.as_ref().and_then(|v| v.watching.as_ref()) {
                self.desk.stream_end_until = self.platform.now_ms() + 4800;
                self.stream_ended =
                    !c.participants.iter().any(|v| v.share.as_ref().is_some_and(|s| &s.track == track));
            }
        } else {
            self.stream_ended = false;
        }
        self.ringing();
        let (joined, sound) =
            voice_transition(&mut self.desk.voice_pending, old.as_deref(), self.call.as_deref());
        if self.desk.failure.is_none()
            && let Some(sound) = sound
        {
            let now = self.platform.now_ms();
            if sound == Sound::Disconnected {
                self.disconnected_sound()
            } else if sound == Sound::LeaveRoom && self.call.is_none() {
                self.desk.leave_at = Some(now + 160)
            } else if !matches!(sound, Sound::JoinRoom | Sound::LeaveRoom) {
                self.play(sound)
            } else if joined || now - self.last_room >= 400 {
                self.play(sound);
                self.last_room = now
            }
        }
        if let Some(c) = &self.call {
            if old.as_ref().is_none_or(|v| v.problem != c.problem) {
                self.problem_hidden = false
            }
            if sharing(c) && old.as_deref().is_none_or(|a| !sharing(a)) {
                self.preview = true
            }
            if !sharing(c) {
                self.preview = false;
            }
            if !transport_ready(c)
                || !self.preview && c.watching.is_none()
                || c.share == ShareState::Starting
                || c.problem.as_ref().is_some_and(|f| f.kind == FailureKind::ShareLost)
            {
                self.expanded = false;
            }
            if transport_ready(c)
                && let Some((room, user)) = &self.watch_user
                && *room == c.room
                && let Some(track) = c
                    .participants
                    .iter()
                    .filter(|v| v.person.id == *user && !v.me)
                    .find_map(|v| v.share.as_ref())
            {
                self.send(Command::Watch(track.track.clone()));
                self.watch_user = None;
            }
            if c.watching.is_some() && old.as_ref().is_none_or(|prev| prev.watching.is_none()) {
                self.preview = false;
                self.side_chat = true;
            }
            let watching = c.watching.is_some()
                && self.chat.as_ref() != Some(&c.room)
                && self.page == Page::Call
                && self.side_chat;
            let watch_room = watching.then(|| c.room.clone());
            if old.as_ref().is_none_or(|o| o.room != c.room) {
                self.unanswered = None;
                // A call can be restored before the user opens its channel.
                let voice = c.room.clone();
                if let Some(space) = self.communities.iter().find(|space| {
                    space.categories.iter().any(|category| category.channels.iter().any(|ch| ch.id == voice))
                }) {
                    if self.community.as_ref() != Some(&space.id) {
                        self.choose_space(space.id.clone(), w, cx);
                    }
                } else if self
                    .room(&voice)
                    .is_some_and(|r| matches!(r.kind, RoomKind::Direct { .. } | RoomKind::Group))
                {
                    self.community = None;
                }
                self.incoming = None;
                self.ringing();
                if matches!(self.dialog, Some(Dialog::Incoming)) {
                    self.close(w, cx)
                }
                self.select_chat(Some(voice), w, cx);
                self.page(Page::Call, w, cx);
            } else if let Some(id) = watch_room {
                self.select_chat(Some(id), w, cx)
            }
        } else {
            self.preview = false;
            self.side_chat = false;
            self.expanded = false;
            self.watch_user = None;
            if matches!(self.dialog, Some(Dialog::Picker | Dialog::CallOptions | Dialog::Volume(..))) {
                self.close(w, cx)
            }
            if self.page == Page::Call {
                self.page(Page::Chat, w, cx)
            }
        }
    }
    pub(super) fn decline(&mut self) {
        if let Some(v) = self.incoming.take() {
            self.send(Command::DeclineCall(v.room))
        }
        self.ringing()
    }
    pub(super) fn incoming_view(&self) -> Div {
        let t = self.t;
        let Some(v) = &self.incoming else { return self.hint(t.loading) };
        let room = v.room.clone();
        let camera = v.video;
        col()
            .items_center()
            .gap_4()
            .child(self.face(&v.from, 100.))
            .child(self.title(v.from.name.to_string(), 25.))
            .when(self.room(&room).is_some_and(|r| r.kind == RoomKind::Group), |d| {
                d.child(bold(t.in_group.replace("{}", self.name(&room)), 16., self.p.accent))
            })
            .child(self.hint(if v.video { t.video_call } else { t.call }))
            .child(center().gap_3().child(self.danger("phone-off", t.decline, Self::dismiss)).child(
                self.primary("phone", t.answer, move |s, w, cx| {
                    s.incoming = None;
                    s.ringing();
                    s.close(w, cx);
                    s.select_chat(Some(room.clone()), w, cx);
                    s.start_voice(room.clone(), false, true, camera, w, cx)
                }),
            ))
    }
    pub(super) fn start_voice(
        &mut self,
        room: RoomId,
        ring: bool,
        microphone: bool,
        camera: bool,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        if self.desk.leaving.is_some() {
            return;
        }
        if self.call.as_ref().is_some_and(|c| c.room == room) {
            return;
        }
        let Some(a) = self.account() else { return };
        let microphone = self.talk.join_with_mic(microphone);
        let local = Participant {
            person: Person { id: a.user_id.clone(), name: a.display_name.clone(), avatar: a.avatar.clone() },
            device: a.device_id.clone(),
            me: true,
            speaking: false,
            microphone: None,
            camera: None,
            share: None,
            deafened: false,
            connected: false,
            undecryptable: false,
            volume_percent: 100,
        };
        self.desk.left_room = None;
        self.desk.previous_voice = self.call.clone();
        self.send(Command::JoinCall { room: room.clone(), ring, microphone, camera });
        self.call_changed(
            Some(Arc::new(Call {
                room,
                phase: CallPhase::Connecting,
                connected_at_ms: None,
                participants: Arc::from([local]),
                quality: CallQuality::Unknown,
                encrypted: false,
                microphone,
                deafened: false,
                share: ShareState::Off,
                watching: None,
                problem: None,
            })),
            w,
            cx,
        )
    }
    pub(super) fn leave_voice(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(call) = self.call.clone() else { return };
        if self.dialog.is_some() {
            self.close(w, cx)
        }
        self.desk.left_room = Some(call.room.clone());
        self.desk.leaving = Some(call);
        self.call_changed(None, w, cx);
        self.send(Command::LeaveCall)
    }
    pub(super) fn join_voice(&mut self, id: RoomId, w: &mut Window, cx: &mut Cx) {
        if self.call.as_ref().is_some_and(|c| c.room == id) {
            self.page(Page::Call, w, cx)
        } else if self.room(&id).is_some_and(|r| r.permissions.join_call) {
            self.start_voice(id, false, true, false, w, cx)
        } else {
            self.error = Some(FailureKind::CallsUnavailable)
        }
    }
    pub(super) fn voice_phase(&self, c: &Call, brief: bool) -> &'static str {
        let t = self.t;
        match voice_state(c) {
            VoiceState::Connecting if brief => t.connecting,
            VoiceState::Connecting => t.voice_wait,
            VoiceState::Calling => t.calling,
            VoiceState::Reconnecting => t.reconnecting,
            VoiceState::OpeningMic if brief => t.voice_starting,
            VoiceState::OpeningMic => t.mic_wait,
            VoiceState::MicUnavailable => t.mic_unavailable,
            VoiceState::Connected => t.connected,
        }
    }
    fn headset(&self, c: &Call) -> Button {
        self.tinted_tool(
            if c.deafened { "volume-x" } else { "headphones" },
            if c.deafened { self.t.listen } else { self.t.deafen },
            if c.deafened { self.p.bad } else { self.p.fg },
            send(Command::SetDeafened(!c.deafened)),
        )
        .bg(rgb(self.p.soft))
    }
    fn microphone(&self, c: &Call) -> Button {
        let changing = self.pending(|cmd| matches!(cmd, Command::SetMicrophone(_)));
        let active = c.phase == CallPhase::Connected
            && c.participants.first().is_some_and(|v| v.me && v.connected && v.microphone == Some(true));
        let state = voice_state(c);
        if self.talk.enabled {
            if !transport_ready(c) {
                return self
                    .tinted_tool("clock", self.voice_phase(c, false), self.p.accent, |_, _, _| {})
                    .bg(rgb(self.p.tint));
            }
            return self.talk_button(active);
        }
        let waiting = !ready(c) && c.microphone && state != VoiceState::MicUnavailable;
        let (symbol, color, surface) = if waiting {
            ("clock", self.p.accent, self.p.tint)
        } else if active {
            ("mic", self.p.fg, self.p.soft)
        } else {
            ("mic-off", self.p.bad, self.p.risk)
        };
        self.tinted_tool(
            symbol,
            if waiting {
                self.voice_phase(c, false).to_owned()
            } else if state == VoiceState::MicUnavailable && !active {
                format!("{} · {}", self.t.mic, self.t.retry)
            } else {
                format!("{} · {}", self.t.mic, if active { self.t.on } else { self.t.off })
            },
            color,
            send(toggle_microphone(c)),
        )
        .relative()
        .when(changing && !waiting, |d| {
            d.child(
                center().absolute().right_0().bottom_0().rounded_full().bg(rgb(self.p.panel)).child(icon(
                    "clock",
                    14.,
                    self.p.accent,
                )),
            )
        })
        .bg(rgb(surface))
        .text_color(rgb(color))
    }
    pub(super) fn call_failure(&self, room: &RoomId, reason: &Failure) -> Div {
        let p = self.p;
        let t = self.t;
        if reason.kind == FailureKind::OpenedElsewhere {
            return row()
                .flex_none()
                .gap_3()
                .px_4()
                .py_2()
                .bg(rgb(p.tint))
                .child(icon("phone", 18., p.accent))
                .child(fill().child(bold(t.call_moved, 15., p.fg)).child(label(t.moved_detail, 14., p.fg)))
                .child(self.tool("x", t.close, |s, _, _| s.desk.failure = None).id("close-call-moved"));
        }
        let lost_share = matches!(&self.desk.share_recovery, Some(ShareRecovery::Ended(id)) if id==room);
        let detail = if lost_share && reason.kind == FailureKind::ConnectionLost {
            t.share_call_failed.to_owned()
        } else if lost_share {
            format!("{} {}", self.failure(reason.kind), t.share_ended)
        } else {
            self.failure(reason.kind)
        };
        let room = room.clone();
        let retry = self.btn("refresh-cw", t.retry, move |s, w, cx| {
            s.desk.failure = None;
            let (ring, microphone, camera) = s
                .desk
                .last_call
                .borrow()
                .as_ref()
                .filter(|v| v.0 == room)
                .map_or((false, false, false), |v| (v.1, v.2, v.3));
            s.start_voice(room.clone(), ring, microphone, camera, w, cx)
        });
        let close = self
            .tool("x", t.close, |s, _, _| {
                s.desk.failure = None;
                s.desk.share_recovery = None
            })
            .id("close-call-failure");
        let mut banner = col().flex_none().bg(rgb(p.risk)).gap_1().px_3().py_1();
        let title = row().gap_2().child(icon("phone-off", 18., p.bad));
        if self.small() {
            banner = banner
                .child(title.child(bold(t.call_failed, 15., p.fg).flex_1()).child(close))
                .child(label(detail, 14., p.fg))
                .child(row().justify_end().child(retry));
        } else {
            banner = banner.child(
                title
                    .child(bold(t.call_failed, 14., p.fg))
                    .child(label(detail, 14., p.fg).min_w_0().flex_1())
                    .child(retry)
                    .child(close),
            );
        }
        banner
    }
    fn stop_share(&mut self) {
        self.desk.share_recovery = None;
        self.send(Command::StopShare)
    }
    fn share_ended(&self, c: &Call) -> bool {
        matches!(&self.desk.share_recovery, Some(ShareRecovery::Ended(id)) if id==&c.room)
            && transport_ready(c)
            && c.share == ShareState::Off
    }
    pub(super) fn call_summary(&self, c: &Call) -> Div {
        let p = self.p;
        let lost =
            self.share_ended(c) || c.problem.as_ref().is_some_and(|f| f.kind == FailureKind::ShareLost);
        let status = match c.share {
            ShareState::Interrupted => self.t.share_paused,
            ShareState::Starting => self.t.share_starting,
            ShareState::On { .. } if transport_ready(c) => self.t.sharing,
            ShareState::On { .. } => self.t.share_paused,
            ShareState::Off if lost => self.t.share_ended,
            ShareState::Off => self.name(&c.room),
        };
        let tone = match voice_state(c) {
            VoiceState::Connected if c.problem.is_some() && !lost => p.accent,
            VoiceState::Connected => p.ok,
            VoiceState::MicUnavailable => p.bad,
            VoiceState::Connecting
            | VoiceState::Reconnecting
            | VoiceState::OpeningMic
            | VoiceState::Calling => p.accent,
        };
        row()
            .flex_none()
            .gap_1()
            .m_3()
            .p_2()
            .bg(rgb(p.panel))
            .rounded(px(14.))
            .child(
                self.hit("return-call", self.voice_phase(c, false), |s, w, cx| s.page(Page::Call, w, cx))
                    .flex_1()
                    .gap_2()
                    .child(icon("signal", 18., tone))
                    .child(
                        fill().child(bold(self.voice_phase(c, true), 13., tone).truncate()).child(
                            label(status.to_owned(), 12., if lost { p.bad } else { p.sub }).truncate(),
                        ),
                    ),
            )
            .child(self.microphone(c).id("summary-mic").size(px(32.)))
            .child(self.headset(c).id("summary-ear").size(px(32.)))
            .child(
                self.tool("phone-off", self.t.leave, Self::leave_voice)
                    .id("summary-leave")
                    .bg(rgb(p.risk))
                    .text_color(rgb(p.bad)),
            )
    }
    /// The user's own badge is informational.
    pub(super) fn live_badge(&self, room: &RoomId, person: &Person) -> Button {
        let id = room.clone();
        let user = person.id.clone();
        let active = self.call.as_ref().filter(|call| call.room == id);
        let text = if active.is_some() { self.t.watch } else { self.t.watch_join };
        let tip = format!("{text} · {}", person.name);
        let button = self
            .interactive(format!("watch-{id}-{user}"), tip.clone(), move |s, w, cx| {
                if let Some(call) = s.call.as_ref().filter(|call| call.room == id) {
                    if let Some(share) = call
                        .participants
                        .iter()
                        .filter(|peer| peer.person.id == user && !peer.me)
                        .find_map(|peer| peer.share.as_ref())
                    {
                        s.send(Command::Watch(share.track.clone()));
                        s.preview = false;
                    }
                } else if s.call.is_none() && s.room(&id).is_some_and(|r| r.permissions.join_call) {
                    s.watch_user = Some((id.clone(), user.clone()));
                }
                s.join_voice(id.clone(), w, cx)
            })
            .child(live(self.t.live));
        self.with_tip(button, tip.into())
    }
    pub(super) fn call_page(&self, cx: &App) -> Div {
        let Some(c) = &self.call else { return div() };
        let t = self.t;
        let p = self.p;
        let chat = self.side_chat && !self.expanded;
        let stacked = self.narrow() && chat;
        let compact = self.width < 850. || self.height < 600.;
        let compact_info = compact || chat && self.width < 1340.;
        let direct = matches!(self.room(&c.room).map(|r| &r.kind), Some(RoomKind::Direct { .. }));
        let track = if self.preview
            && let ShareState::On { preview, .. } = &c.share
        {
            preview.as_ref()
        } else {
            c.watching.as_ref()
        };
        let mut main = fill().overflow_hidden();
        if !self.expanded {
            let id = c.room.clone();
            let mut header = self
                .bar()
                .child(self.tool("arrow-left", t.back, Self::back))
                .child(icon(if direct { "phone" } else { "volume-2" }, 21., p.fg))
                .child(self.title(self.name(&c.room).to_owned(), if compact { 16. } else { 20. }).truncate());
            if !compact
                && !direct
                && let Some(group) = self.community.as_ref().and_then(|id| self.space(id))
            {
                header = header.child(self.hint(format!("· {}", group.name)).truncate())
            }
            let quality = match if ready(c) { c.quality } else { CallQuality::Unknown } {
                CallQuality::Good => p.ok,
                CallQuality::Fair => p.accent,
                CallQuality::Poor => p.bad,
                CallQuality::Unknown => p.sub,
            };
            header = header
                .child(icon("signal", 18., quality))
                .child(label(
                    if let (true, CallClock::Started(start)) = (ready(c), &self.call_clock) {
                        duration(self.platform.now_ms().saturating_sub(*start).max(0) as u64)
                    } else {
                        self.voice_phase(c, compact).to_owned()
                    },
                    13.,
                    p.sub,
                ))
                .child(space());
            if !compact && !direct {
                if self.permissions(&c.room).invite {
                    header = header.child(self.btn("user-plus", t.invite, show(Dialog::Invite(id.clone()))))
                }
                header = header.child(
                    self.tool("users", t.members, move |s, w, cx| s.page(Page::Members(id.clone()), w, cx)),
                )
            }
            main = main.child(header.child(self.tool(
                if chat { "panel-right-close" } else { "panel-right-open" },
                t.chat,
                |s, w, cx| {
                    s.side_chat = !s.side_chat;
                    if s.side_chat
                        && let Some(c) = &s.call
                    {
                        s.select_chat(Some(c.room.clone()), w, cx)
                    }
                },
            )));
            if let Some(v) = c.participants.iter().find(|v| {
                !v.me && v.volume_percent == 0 && self.account().is_some_and(|a| a.user_id == v.person.id)
            }) {
                main = main.child(
                    row()
                        .flex_none()
                        .gap_3()
                        .px_4()
                        .py_2()
                        .bg(rgb(p.tint))
                        .child(icon("volume-x", 18., p.accent))
                        .child(label(t.echo_hint, 14., p.fg).flex_1().min_w_0())
                        .child(self.tinted_tool(
                            "settings",
                            t.volume,
                            p.accent,
                            show(Dialog::Volume(v.person.id.clone(), v.device.clone())),
                        )),
                );
            }
            if self.stream_ended && c.phase == CallPhase::Connected {
                main = main.child(
                    row()
                        .flex_none()
                        .bg(rgb(p.tint))
                        .px_4()
                        .gap_2()
                        .child(self.hint(t.stream_ended).flex_1())
                        .child(self.tool("x", t.close, |s, _, _| s.stream_ended = false)),
                )
            }
            let problem = c
                .problem
                .as_ref()
                .map(|f| f.kind)
                .filter(|kind| {
                    !(self.problem_hidden
                        || c.phase == CallPhase::Reconnecting
                            && matches!(kind, FailureKind::ConnectionLost | FailureKind::ServerUnavailable))
                })
                .or_else(|| self.share_ended(c).then_some(FailureKind::ShareLost));
            if let Some(problem) = problem {
                let ic = match problem {
                    FailureKind::CameraDenied => "video-off",
                    FailureKind::MicrophoneDenied | FailureKind::DeviceNotFound => "mic-off",
                    FailureKind::MicrophoneProcessingUnavailable => "audio-lines",
                    FailureKind::CaptureDenied | FailureKind::ShareSourceClosed | FailureKind::ShareLost => {
                        "monitor-x"
                    }
                    _ => "wifi-off",
                };
                let mut bar = row()
                    .gap_2()
                    .child(icon(ic, 18., p.accent))
                    .child(bold(self.failure(problem), 14., p.accent).flex_1());
                let again = match problem {
                    FailureKind::CameraDenied => {
                        Some(self.btn("video", t.retry, send(Command::SetCamera(true))))
                    }
                    FailureKind::MicrophoneDenied | FailureKind::DeviceNotFound | FailureKind::Unexpected
                        if !self.talk.enabled && voice_state(c) == VoiceState::MicUnavailable =>
                    {
                        Some(self.btn("mic", t.retry, send(Command::SetMicrophone(true))))
                    }
                    FailureKind::ShareLost if transport_ready(c) => {
                        Some(self.btn("screen-share", t.share, show(Dialog::Picker)))
                    }
                    FailureKind::CaptureDenied | FailureKind::ShareSourceClosed => {
                        Some(self.btn("monitor-up", t.choose_again, show(Dialog::Picker)))
                    }
                    _ => None,
                };
                let mut again = again;
                if !compact {
                    bar = bar.children(again.take())
                }
                main = main.child(
                    col()
                        .px_4()
                        .py_2()
                        .flex_none()
                        .bg(rgb(p.tint))
                        .child(bar.child(self.tool("x", t.close, move |s, _, _| {
                            s.problem_hidden = true;
                            if problem == FailureKind::ShareLost {
                                s.desk.share_recovery = None
                            }
                        })))
                        .children(again),
                )
            }
            if let Some((ic, title, detail)) = match &c.share {
                ShareState::Starting if !transport_ready(c) => {
                    Some(("monitor-x", t.share_paused, t.share_wait))
                }
                ShareState::Starting => Some(("clock", t.share_starting, t.share_wait)),
                ShareState::Interrupted => Some(("monitor-x", t.share_paused, t.share_hidden)),
                ShareState::On { .. } if !transport_ready(c) => {
                    Some(("monitor-x", t.share_paused, t.share_hidden))
                }
                ShareState::Off | ShareState::On { .. } => None,
            } {
                main = main.child(
                    row()
                        .gap_3()
                        .px_4()
                        .py_2()
                        .flex_none()
                        .bg(rgb(p.tint))
                        .child(icon(ic, 19., p.accent))
                        .child(
                            col()
                                .min_w_0()
                                .flex_1()
                                .child(bold(title, 14., p.accent))
                                .child(label(detail, 13., p.fg)),
                        )
                        .when(c.share == ShareState::Starting, |d| {
                            d.child(
                                self.tool("screen-share-off", t.stop_share, |s, _, _| s.stop_share())
                                    .id("cancel-share"),
                            )
                        }),
                );
            } else if let ShareState::On { title, preview, audio } = &c.share {
                let sound = match audio {
                    ShareAudio::None => t.game_none,
                    ShareAudio::Application => t.app_audio,
                    ShareAudio::System => t.system_audio,
                };
                main = main.child(
                    row()
                        .px_5()
                        .py_2()
                        .gap_3()
                        .flex_none()
                        .bg(rgb(p.tint))
                        .child(icon("monitor-up", 18., p.accent))
                        .child(bold(t.sharing, 14., p.accent))
                        .child(
                            self.hint(format!("{} · {sound}", title.as_deref().unwrap_or_default()))
                                .flex_1()
                                .truncate(),
                        )
                        .when(preview.is_some(), |d| {
                            d.child(self.btn(
                                "monitor-play",
                                if self.preview { t.hide_preview } else { t.preview },
                                |s, _, _| s.preview = !s.preview,
                            ))
                        }),
                )
            }
        }
        // The participant tile already explains progress. Avoid a second, contradictory mic banner.
        let reconnecting_server = c.phase == CallPhase::Reconnecting
            && c.problem.as_ref().is_some_and(|f| f.kind == FailureKind::ServerUnavailable);
        let connected = voice_state(c) == VoiceState::Connected;
        if reconnecting_server || connected && self.desk.ready_until > 0 {
            let (symbol, status, color) = if reconnecting_server {
                ("clock", t.server_reconnect, p.accent)
            } else if self.talk.enabled && !c.deafened && !c.microphone {
                ("mic", if compact { t.hold_mic_short } else { t.hold_mic }, p.sub)
            } else if c.microphone {
                ("mic", if self.talk.enabled { t.release_mic } else { t.voice_ready }, p.ok)
            } else {
                ("mic-off", t.voice_muted, p.sub)
            };
            main = main.child(
                center()
                    .flex_none()
                    .flex_wrap()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .bg(rgb(p.panel))
                    .child(icon(symbol, 20., color))
                    .child(bold(status, 15., color).text_center()),
            );
        }
        let pad = if compact { 10. } else { 24. };
        // The API reserves index zero for this device. Show it last in the grid.
        let tile = |position: usize, strip| {
            let i = (position + 1) % c.participants.len();
            self.tile(i, &c.participants[i], strip)
        };
        let mut stage = fill().px(px(pad));
        if !ready(c) && c.participants.is_empty() {
            stage = stage
                .items_center()
                .justify_center()
                .child(self.title(self.voice_phase(c, false), 20.).text_center());
        } else if let Some(track) = track.filter(|_| transport_ready(c)) {
            // A static screen may produce no new frames for a long time.
            let playing = self.video.output.size(track).is_some()
                && (self.video.output.method() == VideoMethod::Overlay
                    || self.video.frames.contains_key(track));
            if !playing {
                self.video.next.borrow_mut().insert(track.clone());
                if self.video.output.method() == VideoMethod::Overlay {
                    hide(&*self.video.output, track);
                }
            }
            let owner = c
                .participants
                .iter()
                .enumerate()
                .find(|(_, v)| !self.preview && v.share.as_ref().is_some_and(|s| s.track == *track));
            let mut info = row()
                .h(px(if compact { 44. } else { 65. }))
                .flex_none()
                .gap_2()
                .when_some(owner, |d, (_, v)| {
                    let name = self.participant_name(v, &v.person.name);
                    let title = if self.small() { name } else { t.screen_of.replace("{}", &name) };
                    d.when(self.width >= 360., |d| {
                        d.child(
                            self.person_button(&v.person, "presenter".into())
                                .child(self.face(&v.person, 32.)),
                        )
                    })
                    .child(bold(title, 15., p.fg).min_w_0().truncate())
                })
                .when(self.preview, |d| d.child(bold(t.you, 14., p.fg)))
                .when(playing, |d| d.child(live(t.live)))
                .child(space());
            if let Some((_, v)) = owner
                && v.share.as_ref().is_some_and(|s| s.has_audio)
            {
                info = info.child(self.tool(
                    "volume-2",
                    t.game,
                    show(Dialog::Volume(v.person.id.clone(), v.device.clone())),
                ))
            } else if owner.is_some() && !compact_info {
                info = info.child(self.hint(t.no_audio).max_w(px(185.)).text_size(px(12.)));
            }
            info = info.child(self.tool(
                if self.expanded { "minimize" } else { "maximize" },
                t.fullscreen,
                |s, _, _| s.expanded = !s.expanded,
            ));
            if !self.preview {
                info = if compact_info {
                    info.child(self.tool("monitor-off", t.stop_watch, send(Command::StopWatching)))
                } else {
                    info.child(self.btn("monitor-off", t.stop_watch, send(Command::StopWatching)))
                }
            }
            stage = stage.child(info).child(
                fill().overflow_hidden().context_actions(self, Dialog::Stage).child(if playing {
                    self.video.view(track, 18., false)
                } else {
                    let slow = self
                        .video
                        .last_video
                        .get(track)
                        .is_some_and(|start| self.platform.now_ms().saturating_sub(*start) >= 8000);
                    center()
                        .size_full()
                        .flex_col()
                        .gap_3()
                        .bg(rgb(p.side))
                        .rounded(px(18.))
                        .child(icon("monitor-play", 42., p.accent))
                        .child(bold(if slow { t.share_slow } else { t.share_loading }, 16., p.fg))
                }),
            );
            if !stacked && !self.expanded && self.height > 600. {
                stage = stage.child(
                    row()
                        .mt(px(14.))
                        .gap(px(14.))
                        .h(px(if self.height < 780. { 70. } else { 94. }))
                        .flex_none()
                        .children((0..c.participants.len()).map(|i| tile(i, true))),
                )
            }
        } else {
            let cols = if c.participants.len() < 2 {
                1
            } else if c.participants.len() > 4 && !compact {
                3
            } else {
                2
            };
            stage = stage.pt(px(pad)).gap(px(if compact { 8. } else { 18. }));
            for (row_index, chunk) in c.participants.chunks(cols).enumerate() {
                stage = stage.child(
                    row()
                        .flex_1()
                        .min_h_0()
                        .items_stretch()
                        .gap(px(if compact { 8. } else { 18. }))
                        .children((0..chunk.len()).map(|i| tile(row_index * cols + i, false))),
                )
            }
        }
        main = main.child(stage).child(self.controls(c, compact));
        if stacked {
            col()
                .size_full()
                .child(main.flex_none().h(px((self.height * 0.52).max(226.))))
                .child(self.conversation(true, cx))
        } else {
            row().size_full().items_stretch().child(main).when(chat, |d| {
                d.child(
                    col()
                        .w(px(if self.width >= 1200. { 354. } else { 300. }))
                        .flex_none()
                        .border_l_1()
                        .border_color(rgb(p.line))
                        .bg(rgb(p.side))
                        .child(self.conversation(true, cx)),
                )
            })
        }
    }
    pub(super) fn participant_name(&self, v: &Participant, name: &str) -> String {
        if let Some(c) = &self.call
            && !v.me
            && c.participants.iter().filter(|p| !p.me && p.person.id == v.person.id).count() > 1
        {
            let i = c
                .participants
                .iter()
                .filter(|p| !p.me && p.person.id == v.person.id)
                .position(|p| p.device == v.device)
                .unwrap_or_default();
            format!("{} {}", self.t.device_number.replace("{}", name), i + 1)
        } else {
            name.to_owned()
        }
    }
    pub(super) fn stage_options(&self) -> Div {
        let t = self.t;
        let mut d = col();
        if let Some(c) = &self.call
            && let Some(owner) = c
                .participants
                .iter()
                .find(|p| p.share.as_ref().is_some_and(|v| Some(&v.track) == c.watching.as_ref()))
        {
            d = d.child(self.menu(
                "volume-2",
                t.volume,
                show(Dialog::Volume(owner.person.id.clone(), owner.device.clone())),
            ))
        }
        d.child(self.menu("maximize", t.fullscreen, |s, w, cx| {
            s.close(w, cx);
            s.expanded = !s.expanded
        }))
        .when(!self.preview, |d| {
            d.child(self.menu("monitor-off", t.stop_watch, submit(Command::StopWatching)))
        })
    }
    fn tile(&self, i: usize, v: &Participant, strip: bool) -> Div {
        let t = self.t;
        let p = self.p;
        let palette_index = (i + 3) % 4;
        let glow = if self.light() {
            [0xfff5eb, 0xf1faff, 0xfaf3ff, 0xfffaec]
        } else {
            [0x57413a, 0x344c6a, 0x51396b, 0x52483d]
        }[palette_index];
        let bg = if self.light() {
            [0xece4de, 0xe1ebf4, 0xeee6f6, 0xf0e9dc]
        } else {
            [0x3f3332, 0x2c3c53, 0x3c3052, 0x3d3938]
        }[palette_index];
        let shade = if self.light() {
            [0xeadfdc, 0xd4dfef, 0xe0daee, 0xebe4dc]
        } else {
            [0x2c292f, 0x202634, 0x292437, 0x2a292f]
        }[palette_index];
        let name = if v.me {
            t.you
        } else if self.account().is_some_and(|a| a.user_id == v.person.id) {
            if self.small() { t.short_device } else { t.other_device }
        } else {
            v.person.name.as_ref()
        };
        let mut d = center()
            .context_actions(
                self,
                if v.me {
                    Dialog::CallOptions
                } else {
                    Dialog::Volume(v.person.id.clone(), v.device.clone())
                },
            )
            .relative()
            .flex_1()
            .min_h_0()
            .h_full()
            .overflow_hidden()
            .rounded(px(18.))
            .bg(gpui_kit::linear_gradient(
                140.,
                gpui_kit::linear_color_stop(rgb(glow), 0.06),
                gpui_kit::linear_color_stop(rgb(shade), 0.94),
            ))
            .border_2()
            .border_color(rgb(
                if v.speaking
                    && v.microphone == Some(true)
                    && v.connected
                    && (!v.me || self.call.as_deref().is_some_and(ready))
                {
                    p.ok
                } else {
                    bg
                },
            ));
        let state = if v.me {
            self.call.as_deref().filter(|c| !ready(c)).map(|call| {
                let (symbol, color) = if voice_state(call) == VoiceState::MicUnavailable {
                    ("mic-off", p.bad)
                } else {
                    ("clock", p.accent)
                };
                (symbol, color, self.voice_phase(call, false))
            })
        } else {
            match peer_state(v, self.call.as_deref().is_some_and(transport_ready)) {
                PeerState::Loading => Some(("clock", p.sub, t.waiting_peer)),
                PeerState::Joining => Some(("clock", p.accent, t.joining_room)),
                PeerState::Disconnected => Some(("wifi-off", p.bad, t.disconnected)),
                PeerState::Present => None,
            }
        };
        if let Some((state_icon, tone, text)) = state {
            return d
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .opacity(0.48)
                        .child(self.face(&v.person, if strip || self.small() { 40. } else { 90. })),
                )
                .when(!strip, |d| {
                    d.child(bold(self.participant_name(v, name), 16., p.fg).truncate()).child(
                        center()
                            .gap_2()
                            .rounded(px(12.))
                            .py_2()
                            .px_3()
                            .bg(rgb(p.panel))
                            .child(icon(state_icon, 18., tone))
                            .child(
                                bold(text, if self.small() { 12. } else { 14. }, p.fg)
                                    .text_center()
                                    .min_w_0(),
                            ),
                    )
                })
                .when(strip, |d| d.child(icon(state_icon, 16., tone).absolute().bottom_1().right_1()));
        }
        let camera_track =
            v.camera.as_ref().filter(|_| v.me || self.call.as_deref().is_some_and(transport_ready));
        let camera = camera_track.map(|cam| self.video.camera(cam, self.platform.now_ms()));
        if let Some(state) = camera.filter(|s| *s != CameraStatus::Playing) {
            let stalled = state == CameraStatus::Stalled;
            let color = if stalled { p.accent } else { p.sub };
            let message = if stalled { t.camera_stalled } else { t.camera_wait };
            let status = row()
                .gap_2()
                .rounded(px(12.))
                .px_3()
                .py_2()
                .bg(rgb(p.panel))
                .child(icon(if stalled { "video-off" } else { "video" }, 18., color))
                .when(!strip, |d| d.child(bold(message, 14., color)));
            d = d.child(if strip {
                status
            } else {
                col()
                    .items_center()
                    .gap_2()
                    .when(!self.small(), |d| d.child(self.face(&v.person, 68.)))
                    .child(status)
                    .when(v.me && stalled, |d| d.child(label(t.restart_camera, 14., p.fg).text_center()))
            });
        } else if let Some(cam) = camera_track {
            d = d.child(div().absolute().inset_0().child(self.video.view(cam, 16., true)))
        } else {
            d = d.child(div().flex_none().rounded_full().shadow_lg().child(self.face(
                &v.person,
                if strip {
                    48.
                } else if self.small() {
                    56.
                } else {
                    100.
                },
            )))
        }
        let color = if strip && v.camera.is_none() { p.fg } else { WHITE };
        let info = row()
            .gap_2()
            .px_3()
            .py_2()
            .when(self.small(), |d| d.px_2().gap_1())
            .rounded(px(10.))
            .when(!strip || v.camera.is_some(), |d| {
                d.absolute()
                    .left_3()
                    .bottom_3()
                    .when(self.small(), |d| d.left_2().bottom_2())
                    .max_w(gpui_kit::relative(if self.small() { 0.66 } else { 0.75 }))
                    .bg(rgba(0x17181edc))
            })
            .when(v.undecryptable, |d| d.child(icon("lock-keyhole", 16., p.bad)))
            .when(v.speaking && v.microphone == Some(true), |d| d.child(icon("audio-lines", 16., p.ok)))
            .when(!v.connected, |d| d.child(icon("wifi-off", 16., color)))
            .when(v.deafened, |d| d.child(icon("volume-x", 16., color)))
            .when(v.microphone == Some(false) && !v.deafened, |d| d.child(icon("mic-off", 16., color)))
            .child(
                bold(self.participant_name(v, name), if self.small() { 12. } else { 14. }, color).truncate(),
            )
            .when(
                v.share.is_some() && self.call.as_deref().is_some_and(transport_ready) && !self.small(),
                |d| d.child(icon("monitor-up", 16., color)),
            );
        if !strip || self.width >= 1200. && v.camera.is_none() {
            d = d.child(info)
        }
        if !v.me
            && let Some(share) = &v.share
            && self.call.as_deref().is_some_and(transport_ready)
            && !strip
        {
            d = d.child(
                self.primary("monitor-play", t.watch, send(Command::Watch(share.track.clone())))
                    .id(("watch", i))
                    .absolute()
                    .top_3()
                    .left_3(),
            )
        }
        if !v.me && !strip {
            d = d.child(
                self.tinted_tool(
                    if v.volume_percent == 0 { "volume-x" } else { "volume-2" },
                    format!("{} · {} · {}%", t.volume, name, v.volume_percent),
                    WHITE,
                    show(Dialog::Volume(v.person.id.clone(), v.device.clone())),
                )
                .absolute()
                .right_3()
                .bottom_3()
                .when(self.small(), |d| d.size(px(30.)).right_2().bottom_2())
                .bg(rgba(0x17181edc))
                .text_color(rgb(WHITE)),
            )
        }
        d.when(v.camera.is_some(), |d| d.on_children_prepainted(self.video.cover_layers(true, 0)))
    }
    fn controls(&self, c: &Call, compact: bool) -> Div {
        let t = self.t;
        let p = self.p;
        let cam = c.participants.first().is_some_and(|p| p.camera.is_some());
        let mut d = center()
            .gap(px(if compact { 6. } else { 12. }))
            .h(px(if compact { 62. } else { 106. }))
            .flex_none()
            .child(self.microphone(c))
            .when(self.width >= 420., |d| {
                d.child(self.tool("chevron-down", t.mic, show(Dialog::Devices(false))).size(px(25.)))
            })
            .child(self.headset(c))
            .child(
                self.tinted_tool(
                    if cam { "video" } else { "video-off" },
                    t.camera,
                    if cam { p.fg } else { p.bad },
                    send(Command::SetCamera(!cam)),
                )
                .bg(rgb(if cam { p.soft } else { p.risk }))
                .text_color(rgb(if cam { p.fg } else { p.bad })),
            );
        if self.width >= 420. {
            d = d.child(self.tool("chevron-down", t.camera, show(Dialog::Devices(true))).size(px(25.)))
        }
        let (ic, name) = match c.share {
            ShareState::Starting => ("clock", t.share_starting),
            ShareState::Interrupted | ShareState::On { .. } => ("screen-share-off", t.stop_share),
            ShareState::Off => ("screen-share", t.share),
        };
        let action = |s: &mut Self, w: &mut Window, cx: &mut Cx| {
            if s.call.as_ref().is_some_and(|c| c.share == ShareState::Off) {
                s.show(Dialog::Picker, w, cx)
            } else {
                s.stop_share()
            }
        };
        d = d
            .child(if c.share == ShareState::Starting {
                row()
                    .gap_2()
                    .justify_center()
                    .px_3()
                    .h(px(48.))
                    .rounded(px(16.))
                    .bg(rgb(p.tint))
                    .child(icon(ic, 18., p.accent))
                    .when(!compact, |d| d.child(bold(name, 14., p.accent)))
                    .into_any_element()
            } else if compact {
                self.tool(ic, name, action).bg(rgb(p.soft)).into_any_element()
            } else {
                self.btn(ic, name, action)
                    .h(px(52.))
                    .rounded(px(18.))
                    .when(sharing(c), |d| d.bg(rgb(p.risk)).text_color(rgb(p.bad)))
                    .into_any_element()
            })
            .child(self.tool("ellipsis", t.more, show(Dialog::CallOptions)).id("call-more").bg(rgb(p.soft)));
        let end = if c.phase == CallPhase::Ringing { t.cancel } else { t.leave };
        d.child(if compact {
            self.tinted_tool("phone-off", end, WHITE, Self::leave_voice).bg(rgb(RED))
        } else {
            self.danger("phone-off", end, Self::leave_voice).h(px(52.)).rounded(px(18.))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_times_out_and_recovers_on_a_fresh_frame() {
        assert_eq!(camera_status(false, None, 0), CameraStatus::Starting);
        assert_eq!(camera_status(false, Some(100), 8099), CameraStatus::Starting);
        assert_eq!(camera_status(false, Some(100), 8100), CameraStatus::Stalled);
        assert_eq!(camera_status(true, Some(100), 8100), CameraStatus::Stalled);
        assert_eq!(camera_status(true, Some(8101), 8101), CameraStatus::Playing);
    }

    #[test]
    fn rejects_invalid_frame_dimensions() {
        let mut input = Frame { width: 1, height: 1, bgra: Arc::from([0, 0, 0, 255]), sequence: 1 };
        assert!(frame(&input).is_some());
        input.height = 2;
        assert!(frame(&input).is_none());
        input.height = u32::MAX;
        input.width = u32::MAX;
        assert!(frame(&input).is_none());
    }

    #[test]
    fn call_duration_excludes_ringing_and_survives_reconnection() {
        let mut clock = CallClock::default();
        clock.update(CallPhase::Connecting, None, 0);
        clock.update(CallPhase::Ringing, Some(100), 100);
        clock.update(CallPhase::Ringing, Some(100), 5_000);
        assert!(matches!(clock, CallClock::Ringing));
        clock.update(CallPhase::Connected, Some(100), 6_000);
        clock.update(CallPhase::Reconnecting, Some(100), 9_000);
        clock.update(CallPhase::Connected, Some(100), 10_000);
        assert!(matches!(clock, CallClock::Started(6_000)));
        let mut restored = CallClock::default();
        restored.update(CallPhase::Connected, Some(500), 12_000);
        assert!(matches!(restored, CallClock::Started(500)));
    }

    #[test]
    fn interrupted_share_survives_call_teardown_until_republished() {
        let mut recovery = None;
        let mut c = active_call();
        c.phase = CallPhase::Reconnecting;
        c.share = ShareState::Interrupted;
        ShareRecovery::observe(&mut recovery, None, Some(&c), false);
        assert!(matches!(recovery, Some(ShareRecovery::Interrupted(_))));
        ShareRecovery::observe(&mut recovery, Some(&c), None, false);
        assert!(matches!(recovery, Some(ShareRecovery::Ended(_))));
        c.phase = CallPhase::Connected;
        c.share = ShareState::Off;
        ShareRecovery::observe(&mut recovery, None, Some(&c), false);
        assert!(matches!(recovery, Some(ShareRecovery::Ended(_))));
        c.share = ShareState::Starting;
        ShareRecovery::observe(&mut recovery, None, Some(&c), false);
        assert!(recovery.is_none());
    }

    #[test]
    fn leaving_voice_does_not_report_a_lost_share() {
        let mut c = active_call();
        c.share = ShareState::Interrupted;
        let mut recovery = Some(ShareRecovery::Interrupted(c.room.clone()));
        ShareRecovery::observe(&mut recovery, Some(&c), None, true);
        assert!(recovery.is_none());
    }

    fn active_call() -> Call {
        Call {
            microphone: true,
            deafened: false,
            room: RoomId::new("!r:test"),
            phase: CallPhase::Connected,
            connected_at_ms: None,
            participants: Arc::from([Participant {
                person: Person { id: UserId::new("me"), name: "Me".into(), avatar: None },
                device: DeviceId::new("local"),
                me: true,
                connected: true,
                microphone: Some(true),
                deafened: false,
                speaking: false,
                camera: None,
                share: None,
                undecryptable: false,
                volume_percent: 100,
            }]),
            quality: CallQuality::Good,
            encrypted: true,
            share: ShareState::Off,
            watching: None,
            problem: None,
        }
    }
    #[test]
    fn remote_join_is_distinct_from_mute_and_local_reconnect() {
        let mut c = active_call();
        let peer = &mut Arc::make_mut(&mut c.participants)[0];
        peer.me = false;
        peer.microphone = None;
        assert_eq!(peer_state(peer, true), PeerState::Joining);
        assert_eq!(peer_state(peer, false), PeerState::Loading);
        peer.microphone = Some(false);
        assert_eq!(peer_state(peer, true), PeerState::Present);
        peer.connected = false;
        assert_eq!(peer_state(peer, true), PeerState::Disconnected);
        assert_eq!(peer_state(peer, false), PeerState::Loading);
    }

    #[test]
    fn unknown_microphone_is_not_ready_to_speak() {
        let mut call = active_call();
        Arc::make_mut(&mut call.participants)[0].microphone = None;
        assert!(transport_ready(&call));
        assert!(!ready(&call));
        call.microphone = false;
        assert!(ready(&call));
    }

    #[test]
    fn share_needs_publication_and_transport() {
        let mut call = active_call();
        for state in [ShareState::Off, ShareState::Starting, ShareState::Interrupted] {
            call.share = state;
            assert!(!sharing(&call));
        }
        call.share = ShareState::On { title: None, preview: None, audio: ShareAudio::None };
        assert!(sharing(&call));
        call.phase = CallPhase::Reconnecting;
        assert!(!sharing(&call));
    }

    #[test]
    fn rounded_covers_leave_the_corners_visible() {
        let mut covers = Vec::new();
        cover_rounded(&mut covers, Rect { x: 0., y: 0., width: 120., height: 38. }, 9);
        let covered =
            |x, y| covers.iter().any(|r| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height);
        assert!(!covered(0., 0.));
        assert!(!covered(119., 37.));
        assert!(covered(60., 0.));
        assert!(covered(0., 19.));
        assert!(covered(60., 37.));
    }

    #[test]
    fn only_announce_join_when_the_requested_microphone_is_live() {
        let active = active_call();
        for phase in [CallPhase::Connecting, CallPhase::Reconnecting] {
            let mut pending = false;
            let mut waiting = active.clone();
            waiting.phase = phase;
            Arc::make_mut(&mut waiting.participants)[0].microphone = Some(false);
            assert_eq!(voice_transition(&mut pending, None, Some(&waiting)), (false, None));
            let mut transport = waiting.clone();
            transport.phase = CallPhase::Connected;
            assert_eq!(voice_transition(&mut pending, Some(&waiting), Some(&transport)), (false, None));
            assert_eq!(voice_transition(&mut pending, Some(&transport), Some(&transport)), (false, None));
            assert_eq!(
                voice_transition(&mut pending, Some(&transport), Some(&active)),
                (true, Some(Sound::JoinRoom))
            );
            assert_eq!(voice_transition(&mut pending, Some(&active), Some(&active)), (false, None));
        }
    }
    #[test]
    fn connection_mic_setup_permission_and_mute_are_distinct() {
        let mut call = active_call();
        call.phase = CallPhase::Connecting;
        Arc::make_mut(&mut call.participants)[0].microphone = None;
        assert_eq!(voice_state(&call), VoiceState::Connecting);
        call.phase = CallPhase::Ringing;
        assert_eq!(voice_state(&call), VoiceState::Calling);
        call.phase = CallPhase::Reconnecting;
        assert_eq!(voice_state(&call), VoiceState::Reconnecting);
        call.phase = CallPhase::Connected;
        assert_eq!(voice_state(&call), VoiceState::OpeningMic);
        assert!(matches!(toggle_microphone(&call), Command::SetMicrophone(false)));
        call.microphone = false;
        Arc::make_mut(&mut call.participants)[0].microphone = Some(false);
        assert_eq!(voice_state(&call), VoiceState::Connected);
        call.problem = Some(Failure::new(FailureKind::MicrophoneDenied, "test"));
        assert_eq!(voice_state(&call), VoiceState::MicUnavailable);
        assert!(matches!(toggle_microphone(&call), Command::SetMicrophone(true)));
        call.microphone = true;
        call.problem = Some(Failure::new(FailureKind::DeviceNotFound, "lost device"));
        assert!(matches!(toggle_microphone(&call), Command::SetMicrophone(true)));
        Arc::make_mut(&mut call.participants)[0].microphone = Some(true);
        assert!(matches!(toggle_microphone(&call), Command::SetMicrophone(false)));
        call.participants = Arc::default();
        assert_eq!(voice_state(&call), VoiceState::Connecting);
    }

    #[test]
    fn cancelling_during_join_never_plays_a_connection_sound() {
        let mut waiting = active_call();
        waiting.phase = CallPhase::Connecting;
        let mut pending = true;
        assert_eq!(voice_transition(&mut pending, Some(&waiting), None), (false, None));
        assert!(!pending);
    }
    #[test]
    fn sound_only_on_transition() {
        let mut call = active_call();
        assert_eq!(sound_change(None, Some(&call)), Some(Sound::JoinRoom));
        assert_eq!(sound_change(Some(&call), Some(&call)), None);
        let mut waiting = call.clone();
        Arc::make_mut(&mut waiting.participants)[0].microphone = Some(false);
        assert!(!ready(&waiting));
        assert_eq!(sound_change(None, Some(&waiting)), None);
        assert_eq!(sound_change(Some(&waiting), Some(&call)), Some(Sound::MicrophoneOn));
        waiting.microphone = false;
        assert!(ready(&waiting));
        waiting.phase = CallPhase::Reconnecting;
        assert!(!ready(&waiting));
        let before = call.clone();
        call.microphone = false;
        assert_eq!(sound_change(Some(&before), Some(&call)), Some(Sound::MicrophoneOff));
        assert_eq!(sound_change(Some(&call), Some(&before)), Some(Sound::MicrophoneOn));
        call.deafened = true;
        assert_eq!(sound_change(Some(&before), Some(&call)), Some(Sound::Deafened));
        assert_eq!(sound_change(Some(&call), Some(&before)), Some(Sound::Undeafened));
        call.deafened = false;
        call.microphone = true;
        call.phase = CallPhase::Reconnecting;
        assert_eq!(sound_change(Some(&call), Some(&call)), None);
        assert_eq!(sound_change(Some(&before), Some(&call)), Some(Sound::Disconnected));
        call.phase = CallPhase::Connected;
        call.share = ShareState::On { title: None, preview: None, audio: ShareAudio::None };
        assert_eq!(sound_change(Some(&before), Some(&call)), Some(Sound::ShareStarted));
        assert_eq!(sound_change(Some(&call), Some(&before)), Some(Sound::ShareEnded));
        assert_eq!(sound_change(Some(&call), None), Some(Sound::LeaveRoom));
    }
}
