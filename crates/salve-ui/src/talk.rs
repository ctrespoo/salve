//! Push to talk is opt-in and local to the focused Salve window. Both the
//! microphone button and F8 require a fresh press in a connected call.

use super::*;
use gpui_kit::{MouseButton, MouseUpEvent, TouchDragEvent, TouchPhase};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Input {
    Key,
    Mouse,
    Touch,
}

#[derive(Default)]
pub(super) struct Talk {
    pub(super) enabled: bool,
    pub(super) muted: bool,
    pub(super) processing: MicrophoneProcessing,
    held: Option<(RoomId, Input)>,
}

impl Talk {
    pub(super) fn load(platform: &dyn Platform) -> Self {
        Self {
            enabled: platform.read_setting("push_to_talk").as_deref() == Some("1"),
            muted: platform.read_setting("join_muted").as_deref() == Some("1"),
            processing: MicrophoneProcessing {
                echo_cancellation: platform.read_setting("echo_cancellation").as_deref() != Some("0"),
                noise_suppression: platform.read_setting("noise_suppression").as_deref() != Some("0"),
            },
            held: None,
        }
    }

    fn start(&mut self, room: &RoomId, source: Input) -> Option<Command> {
        if !self.enabled || self.held.is_some() {
            return None;
        }
        self.held = Some((room.clone(), source));
        Some(Command::PushToTalk { room: room.clone(), pressed: true })
    }

    fn end(&mut self, source: Option<Input>) -> Option<Command> {
        if let Some((_, current)) = &self.held
            && source.is_some_and(|s| s != *current)
        {
            return None;
        }
        let (room, _) = self.held.take()?;
        Some(Command::PushToTalk { room, pressed: false })
    }

    pub(super) fn join_with_mic(&self, requested: bool) -> bool {
        requested && !self.muted && !self.enabled
    }
}

impl Salve {
    pub(super) fn toggle_talk(&mut self, _: &mut Window, _: &mut Cx) {
        self.release_talk(None);
        self.talk.enabled = !self.talk.enabled;
        self.save_preference("push_to_talk", if self.talk.enabled { "1" } else { "0" });
        if self.call.is_some() {
            // This also clears an automatic restore after deafening.
            self.send(Command::SetMicrophone(false));
        }
    }

    pub(super) fn press_talk(&mut self, input: Input, window: &Window) -> bool {
        if !window.is_window_active() || self.saving() || self.dialog.is_some() || self.desk.leaving.is_some()
        {
            return false;
        }
        let Some(call) = self.call.as_deref() else { return false };
        if !call::transport_ready(call)
            || call.microphone
            || call.deafened
            || call.participants[0].microphone != Some(false)
        {
            return false;
        }
        if let Some(command) = self.talk.start(&call.room, input) {
            self.send(command);
            return true;
        }
        false
    }

    pub(super) fn release_talk(&mut self, source: Option<Input>) {
        if let Some(cmd) = self.talk.end(source) {
            self.send(cmd);
        }
    }

    pub(super) fn talk_button(&self, active: bool) -> Button {
        let p = self.p;
        let color = if active { p.ok } else { p.accent };
        let title = if active { self.t.release_mic } else { self.t.hold_mic };
        let begin = self.weak.clone();
        let touch = self.weak.clone();
        let release = self.weak.clone();
        self.tinted_tool(if active { "mic" } else { "mic-off" }, title, color, |_, _, _| {})
            .relative()
            .bg(rgb(if active { p.soft } else { p.tint }))
            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                if w.last_input_was_touch() {
                    return;
                }
                let _ = begin.update(cx, |s, cx| {
                    if s.press_talk(Input::Mouse, w) {
                        cx.notify();
                    }
                });
            })
            .child(
                canvas(
                    |bounds, w, _| w.insert_hitbox(bounds, gpui_kit::HitboxBehavior::Normal),
                    move |_, hitbox, w, _| {
                        // Capture: the button's own click stops the bubble before the root sees it.
                        w.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                            if phase.capture() && event.button == MouseButton::Left {
                                let _ = release.update(cx, |s, cx| {
                                    s.release_talk(Some(Input::Mouse));
                                    cx.notify();
                                });
                            }
                        });
                        w.on_mouse_event(move |event: &TouchDragEvent, phase, w, cx| {
                            if !phase.bubble() {
                                return;
                            }
                            let started = event.phase == TouchPhase::Started;
                            if started
                                && (!hitbox.bounds.contains(&event.start_position)
                                    || !hitbox.is_hovered_at(event.start_position, w))
                            {
                                return;
                            }
                            // The compact sidebar and main call controls can
                            // both be visible. Only the starting button can
                            // cancel a held finger on a movement.
                            if event.phase == TouchPhase::Moved
                                && (!hitbox.bounds.contains(&event.start_position)
                                    || hitbox.bounds.contains(&event.position))
                            {
                                return;
                            }
                            let _ = touch.update(cx, |s, cx| {
                                if started {
                                    if !s.press_talk(Input::Touch, w) {
                                        return;
                                    }
                                    w.prevent_default();
                                    cx.stop_propagation();
                                } else {
                                    s.release_talk(Some(Input::Touch));
                                }
                                cx.notify();
                            });
                        });
                    },
                )
                .absolute()
                .inset_0()
                .size_full(),
            )
    }
}

/// Native activation changes cover normal focus transitions. Some browsers
/// cancel pointer capture without a mouse-up, or suspend a page before the
/// next paint. Release on those events independently of widget hit testing.
#[cfg(target_arch = "wasm32")]
pub(super) fn listen(cx: &mut Cx) {
    use wasm_bindgen::{JsCast, closure::Closure};
    let Some(browser) = web_sys::window() else { return };
    let view = cx.weak_entity();
    let app = cx.to_async();
    let callback = Closure::<dyn FnMut()>::new(move || {
        let app = app.clone();
        let view = view.clone();
        wasm_bindgen_futures::spawn_local(async move {
            app.update(|cx| {
                let _ = view.update(cx, |s, _| s.release_talk(None));
            });
        });
    });
    for name in ["blur", "pagehide", "pointercancel"] {
        let _ = browser.add_event_listener_with_callback(name, callback.as_ref().unchecked_ref());
    }
    cx.on_release(move |_, _| {
        for name in ["blur", "pagehide", "pointercancel"] {
            let _ = browser.remove_event_listener_with_callback(name, callback.as_ref().unchecked_ref());
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_is_opt_in_scoped_to_one_room_and_needs_its_own_release() {
        let a = RoomId::new("first");
        let b = RoomId::new("second");
        let mut talk = Talk::default();
        assert!(talk.join_with_mic(true));
        assert!(talk.start(&a, Input::Key).is_none());
        talk.enabled = true;
        assert!(!talk.join_with_mic(true));
        assert_eq!(talk.start(&a, Input::Key), Some(Command::PushToTalk { room: a.clone(), pressed: true }));
        assert!(talk.start(&a, Input::Key).is_none());
        assert!(talk.start(&b, Input::Touch).is_none());
        assert!(talk.end(Some(Input::Mouse)).is_none());
        assert_eq!(talk.end(None), Some(Command::PushToTalk { room: a, pressed: false }));
        assert!(talk.end(Some(Input::Key)).is_none());
        assert!(talk.start(&b, Input::Touch).is_some());
        assert_eq!(talk.end(Some(Input::Touch)), Some(Command::PushToTalk { room: b, pressed: false }));
        talk.enabled = false;
        talk.muted = true;
        assert!(!talk.join_with_mic(true));
        talk.muted = false;
        assert!(!talk.join_with_mic(false));
    }
}
