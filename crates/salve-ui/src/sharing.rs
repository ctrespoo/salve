use super::*;

fn preserve_choice(source: &mut Option<ShareSourceId>, audio: &mut ShareAudio, items: &[ShareSource]) {
    if let Some(item) = items.iter().find(|v| Some(&v.id) == source.as_ref()) {
        if !item.audio.contains(audio) {
            *audio = ShareAudio::None
        }
    } else {
        *source = None;
        *audio = ShareAudio::None
    }
}
/// Only our own capture matters. Keep the shield up during reconnection,
/// transport teardown and the interval before the actor publishes a call.
pub(super) fn local_capture(share: &ShareState) -> bool {
    match share {
        ShareState::Off => false,
        ShareState::Starting | ShareState::On { .. } | ShareState::Interrupted => true,
    }
}

impl Salve {
    pub(super) fn sharing_privately(&self) -> bool {
        self.stream_privacy
            && ([self.call.as_deref(), self.desk.leaving.as_deref(), self.desk.previous_voice.as_deref()]
                .into_iter()
                .flatten()
                .any(|call| local_capture(&call.share))
                || self.call.is_some()
                    && self.pending(|cmd| matches!(cmd, Command::StartShare { .. } | Command::StopShare)))
    }

    pub(super) fn alerts_paused(&self) -> bool {
        self.quiet_now() || self.sharing_privately()
    }

    pub(super) fn refresh_picker(&mut self, picker: SharePicker, cx: &mut Cx) {
        // A refresh keeps the list, and the choice made in it, until the new one arrives.
        if matches!((&self.picker, &picker), (SharePicker::Sources(_), SharePicker::Loading)) {
            return;
        }
        let mut previous = std::mem::take(&mut self.thumbs);
        let mut initial = true;
        if let SharePicker::Sources(items) = &picker {
            let old = match &self.picker {
                SharePicker::Sources(all) => Some(all),
                _ => None,
            };
            for source in items.iter() {
                let Some(frame) = &source.thumbnail else { continue };
                let unchanged = old
                    .and_then(|all| all.iter().find(|s| s.id == source.id))
                    .and_then(|s| s.thumbnail.as_ref())
                    .is_some_and(|f| f.sequence == frame.sequence && Arc::ptr_eq(&f.bgra, &frame.bgra));
                let image = if unchanged { previous.remove(&source.id) } else { call::frame(frame) };
                if let Some(image) = image {
                    self.thumbs.insert(source.id.clone(), image);
                }
            }
            if old.is_some() {
                initial = false;
                preserve_choice(&mut self.source, &mut self.audio, items)
            } else {
                self.screens = !items.iter().any(|s| s.kind == ShareSourceKind::Window);
            }
        }
        for image in previous.into_values() {
            cx.drop_image(image, None)
        }
        self.picker = picker;
        if initial {
            self.choose_source(None)
        }
    }
}
impl Salve {
    pub(super) fn call_options(&self) -> Div {
        let t = self.t;
        let Some(c) = &self.call else { return div() };
        let quality = match c.quality {
            CallQuality::Good => t.good,
            CallQuality::Fair => t.fair,
            CallQuality::Poor => t.poor,
            CallQuality::Unknown => "—",
        };
        let mut d = col()
            .gap_1()
            .when(c.phase == CallPhase::Connected, |d| {
                d.child(self.hint(format!("{} · {quality}", t.quality))).child(self.hint(
                    self.encryption(if c.encrypted {
                        Encryption::Encrypted
                    } else {
                        Encryption::NotEncrypted
                    }),
                ))
            })
            .when(!call::ready(c), |d| d.child(self.hint(self.voice_phase(c, false))))
            .child(self.menu("settings", t.devices, |s, w, cx| {
                s.close(w, cx);
                s.page(Page::Settings(Tab::Devices), w, cx)
            }));
        for (i, v) in c.participants.iter().enumerate().filter(|(_, v)| !v.me) {
            d = d.child(
                self.menu(
                    "volume-2",
                    self.participant_name(v, &v.person.name),
                    show(Dialog::Volume(v.person.id.clone(), v.device.clone())),
                )
                .id(("person", i)),
            );
            if let Some(share) = &v.share
                && call::transport_ready(c)
                && v.connected
                && c.watching.as_ref() != Some(&share.track)
            {
                d = d.child(self.menu(
                    "monitor-play",
                    format!("{} · {}", t.watch, v.person.name),
                    submit(Command::Watch(share.track.clone())),
                ))
            }
        }
        d
    }
    pub(super) fn volumes(&self, user: &UserId, device: &DeviceId) -> Div {
        let Some(v) = self
            .call
            .as_ref()
            .and_then(|c| c.participants.iter().find(|v| &v.person.id == user && &v.device == device))
        else {
            return self.hint(self.t.missing);
        };
        let control = |name: &'static str, value: u16, track: Option<TrackId>| {
            let proposed = self.requests.jobs.borrow().iter().rev().find_map(|j| match &j.cmd {
                Command::SetParticipantVolume { user: who, percent } if track.is_none() && user == who => {
                    Some(*percent)
                }
                Command::SetShareVolume { track: id, percent } if Some(id) == track.as_ref() => {
                    Some(*percent)
                }
                _ => None,
            });
            let value = proposed.unwrap_or(value);
            let weak = self.weak.clone();
            let id = user.clone();
            let bounds = Rc::new(Cell::new((0f32, 1f32)));
            let area = bounds.clone();
            let change = move |x: gpui_kit::Pixels, cx: &mut App| {
                let (left, width) = bounds.get();
                let percent = (((f32::from(x) - left) / width).clamp(0., 1.) * 200.).round() as u16;
                let _ = weak.update(cx, |s, cx| {
                    cx.notify();
                    s.send(if let Some(t) = &track {
                        Command::SetShareVolume { track: t.clone(), percent }
                    } else {
                        Command::SetParticipantVolume { user: id.clone(), percent }
                    })
                });
            };
            let drag = change.clone();
            let p = self.p;
            let ratio = f32::from(value.min(200)) / 200.;
            col()
                .gap_1()
                .child(row().child(bold(name, 14., p.fg).flex_1()).child(label(
                    format!("{value}%"),
                    14.,
                    p.accent,
                )))
                .child(
                    row()
                        .id(format!("volume-{name}"))
                        .when(proposed.is_some(), |d| d.opacity(0.68))
                        .w_full()
                        .h(px(26.))
                        .cursor_pointer()
                        .relative()
                        .child(
                            div().h(px(6.)).w_full().rounded_full().bg(rgb(p.line)).child(
                                div().h_full().w(gpui_kit::relative(ratio)).rounded_full().bg(rgb(SUN)),
                            ),
                        )
                        .child(
                            div()
                                .size(px(14.))
                                .absolute()
                                .left(gpui_kit::relative(ratio))
                                .ml(px(-7.))
                                .top(px(6.))
                                .rounded_full()
                                .bg(rgb(p.fg)),
                        )
                        .child(
                            canvas(
                                move |b, _, _| area.set((b.left().into(), b.size.width.into())),
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0()
                            .size_full(),
                        )
                        .on_mouse_down(gpui_kit::MouseButton::Left, move |e, _, cx| change(e.position.x, cx))
                        .on_mouse_move(move |e, _, cx| {
                            if e.pressed_button == Some(gpui_kit::MouseButton::Left) {
                                drag(e.position.x, cx)
                            }
                        }),
                )
        };
        let mut d = col().px_2().gap_2().child(control(self.t.volume, v.volume_percent, None));
        if self
            .call
            .as_ref()
            .is_some_and(|c| c.participants.iter().filter(|p| !p.me && p.person.id == *user).count() > 1)
        {
            d = d.child(self.hint(self.t.people_volume))
        }
        if let Some(share) = &v.share
            && share.has_audio
        {
            d = d.child(control(self.t.game, share.volume_percent, Some(share.track.clone())))
        }
        let actions = col()
            .gap_3()
            .child(self.menu("user", self.t.person_profile, show(Dialog::Person(v.person.clone()))))
            .when_else(
                self.account().is_some_and(|a| a.user_id == *user),
                |d| {
                    d.child(bold(self.t.other_device, 14., self.p.accent))
                        .when(v.volume_percent == 0, |d| d.child(self.hint(self.t.echo_hint)))
                },
                |d| {
                    d.child(self.menu("message-circle", self.t.message, {
                        let id = user.clone();
                        move |s, w, cx| s.submit_form(Command::StartDirect(id.clone()), w, cx)
                    }))
                },
            );
        d.child(self.rule()).child(actions)
    }
    pub(super) fn choose_source(&mut self, id: Option<ShareSourceId>) {
        self.source = None;
        self.audio = ShareAudio::None;
        if let SharePicker::Sources(all) = &self.picker
            && let Some(v) = all.iter().find(|v| {
                id.as_ref().map_or((v.kind == ShareSourceKind::Screen) == self.screens, |id| v.id == *id)
            })
        {
            self.source = Some(v.id.clone());
            self.audio = v.audio.first().copied().unwrap_or(ShareAudio::None)
        }
    }
    pub(super) fn picker_view(&self) -> Div {
        let t = self.t;
        let p = self.p;
        let Some(c) = &self.call else { return self.hint(t.lost) };
        let mut d = col().gap_4().child(self.hint(t.who_sees.replace("{}", self.name(&c.room))));
        let mut system = false;
        match &self.picker {
            SharePicker::Loading => return d.child(self.hint(t.loading)),
            SharePicker::Unavailable(f) => {
                return d.child(self.hint(self.failure(f.kind))).child(self.btn(
                    "refresh-cw",
                    t.retry,
                    show(Dialog::Picker),
                ));
            }
            SharePicker::System { audio_may_be_available } => {
                system = true;
                d = d.child(self.hint(t.system_picker)).child(self.hint(t.screen_warning));
                if *audio_may_be_available {
                    d = d.child(self.toggle(t.game, self.audio != ShareAudio::None, |s, _, _| {
                        s.audio =
                            if s.audio == ShareAudio::None { ShareAudio::System } else { ShareAudio::None }
                    }))
                }
            }
            SharePicker::Sources(all) => {
                d = d.child(
                    row()
                        .gap_2()
                        .child(self.choice(t.windows, !self.screens, |s, _, _| {
                            s.screens = false;
                            s.choose_source(None)
                        }))
                        .child(self.choice(t.screens, self.screens, |s, _, _| {
                            s.screens = true;
                            s.choose_source(None)
                        }))
                        .child(space())
                        .child(self.tool("refresh-cw", t.retry, send(Command::RefreshShareSources))),
                );
                let width = if self.width < 680. { (self.width - 76.).min(340.) } else { 296. };
                let mut grid = row().flex_wrap().gap_4();
                for v in all.iter().filter(|v| (v.kind == ShareSourceKind::Screen) == self.screens) {
                    let id = v.id.clone();
                    let selected = self.source.as_ref() == Some(&id);
                    let mut preview = center()
                        .w_full()
                        .h(px(width * 0.56))
                        .rounded(px(12.))
                        .overflow_hidden()
                        .bg(rgb(p.panel));
                    if let Some(image) = self.thumbs.get(&v.id) {
                        preview = preview.child(
                            img(image.clone()).size_full().object_fit(ObjectFit::Contain).rounded(px(10.)),
                        )
                    } else {
                        preview = preview.child(icon(
                            if self.screens { "monitor" } else { "file-text" },
                            36.,
                            p.sub,
                        ))
                    }
                    grid = grid.child(
                        self.hit(format!("source-{id}"), v.title.to_string(), move |s, _, _| {
                            s.choose_source(Some(id.clone()))
                        })
                        .flex_col()
                        .items_stretch()
                        .w(px(width))
                        .gap_2()
                        .child(preview.border_2().border_color(rgb(if selected { SUN } else { p.line })))
                        .child(
                            bold(v.title.to_string(), 14., if selected { p.accent } else { p.fg }).truncate(),
                        ),
                    )
                }
                d = d.child(grid);
                let Some(src) = all.iter().find(|v| Some(&v.id) == self.source.as_ref()) else {
                    return d.child(self.hint(t.none));
                };
                let mut audio =
                    col().gap_2().bg(rgb(p.panel)).rounded(px(14.)).p_4().child(bold(t.game, 15., p.fg));
                let mut has_audio = false;
                for kind in [ShareAudio::Application, ShareAudio::System] {
                    if src.audio.contains(&kind) {
                        has_audio = true;
                        audio = audio.child(self.toggle(
                            if kind == ShareAudio::Application { t.app_audio } else { t.system_audio },
                            self.audio == kind,
                            move |s, _, _| s.audio = if s.audio == kind { ShareAudio::None } else { kind },
                        ))
                    }
                }
                if !has_audio || self.audio == ShareAudio::None {
                    audio = audio.child(self.hint(format!(
                        "{} · {}",
                        t.game_none,
                        if c.participants.first().is_some_and(|v| v.microphone == Some(true)) {
                            t.mic_on
                        } else {
                            t.mic_off
                        }
                    )))
                }
                d = d.child(audio);
                if self.screens {
                    d = d.child(label(t.screen_warning, 14., p.accent))
                }
            }
        }
        if self.stream_privacy {
            d = d.child(
                row()
                    .gap_2()
                    .items_start()
                    .child(icon("eye-off", 17., p.sub))
                    .child(self.hint(t.stream_privacy_on).flex_1().min_w_0()),
            );
        }
        d.child(self.footer(
            if self.audio == ShareAudio::None { t.silent } else { t.start },
            move |s, w, cx| {
                if s.source.is_none() && !system {
                    return;
                }
                s.send(Command::StartShare { source: s.source.clone(), audio: s.audio });
                s.refresh_badge(w);
                s.ringing();
                s.close(w, cx)
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capture_privacy_survives_start_and_network_interruption() {
        assert!(!local_capture(&ShareState::Off));
        assert!(local_capture(&ShareState::Starting));
        assert!(local_capture(&ShareState::Interrupted));
        assert!(local_capture(&ShareState::On { title: None, preview: None, audio: ShareAudio::None }));
    }

    #[test]
    fn thumbnail_refresh_cannot_switch_window_or_enable_audio() {
        let windows = ["a", "b"].map(|id| ShareSource {
            id: ShareSourceId::new(id),
            kind: ShareSourceKind::Window,
            title: id.into(),
            thumbnail: None,
            audio: Arc::from([ShareAudio::Application]),
        });
        let mut source = Some(windows[1].id.clone());
        let mut audio = ShareAudio::None;
        preserve_choice(&mut source, &mut audio, &windows);
        assert_eq!(source.as_ref(), Some(&windows[1].id));
        assert_eq!(audio, ShareAudio::None);
        audio = ShareAudio::Application;
        preserve_choice(&mut source, &mut audio, &windows[..1]);
        assert_eq!(source, None);
        assert_eq!(audio, ShareAudio::None)
    }
}
