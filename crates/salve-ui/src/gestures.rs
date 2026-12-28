//! Reply by swiping a message towards the centre of the conversation.
//! GPUI selects an axis after touch slop. Only consume horizontal finger pans,
//! leaving vertical scroll, mouse wheels and long presses to their handlers.

use super::*;
use gpui_kit::{ScrollDelta, ScrollEvent, ScrollSource, TouchPhase};

const THRESHOLD: f32 = 58.;

#[derive(Default)]
pub(super) struct ReplySwipe {
    target: Option<MessageId>,
    distance: f32,
}

#[derive(PartialEq, Eq, Debug)]
enum Step {
    Ignore,
    Tracking,
    Commit,
}

impl ReplySwipe {
    fn update(&mut self, id: &MessageId, phase: TouchPhase, dx: f32) -> Step {
        if phase == TouchPhase::Started {
            self.target = None;
            self.distance = 0.;
            if dx < 0. {
                return Step::Ignore;
            }
            // Catching an inertial scroll emits a zero-distance start before
            // the next touch move selects a new axis. Keep that start, but let
            // the parent scroll view handle it until we see horizontal motion.
            self.target = Some(id.clone());
            if dx == 0. {
                return Step::Ignore;
            }
        }
        if self.target.as_ref() != Some(id) {
            return Step::Ignore;
        }
        // Zero-distance events also terminate vertical pans. Allow the parent
        // to finish scrolling when no horizontal motion ever arrived.
        if self.distance == 0. && dx == 0. {
            if matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled) {
                self.target = None;
            }
            return Step::Ignore;
        }
        self.distance = (self.distance + dx).clamp(0., THRESHOLD + 28.);
        if matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            self.target = None;
            if phase == TouchPhase::Ended && self.distance >= THRESHOLD {
                return Step::Commit;
            }
        }
        Step::Tracking
    }

    pub(super) fn offset(&self, id: &MessageId) -> Option<(f32, bool)> {
        if self.target.as_ref() == Some(id) && self.distance > 0. {
            Some((self.distance * 0.75, self.distance >= THRESHOLD))
        } else {
            None
        }
    }
}

impl Salve {
    pub(super) fn swipe_to_reply(&self, item: Div, message: &Arc<Message>) -> Div {
        if !self.desk.selected_messages.is_empty()
            || self.platform.kind() != PlatformKind::Web
            || self.dialog.is_some()
            || self.recorder.is_some()
            || matches!(self.compose, Compose::Edit(..))
            || !messages::sent(message)
            || !self.current().is_some_and(|r| r.permissions.send)
        {
            return item;
        }
        let weak = self.weak.clone();
        let message = Arc::clone(message);
        item.on_scroll(move |event: &ScrollEvent, w, cx| {
            if event.source != ScrollSource::Touch {
                return;
            }
            let ScrollDelta::Pixels(delta) = event.delta else { return };
            if delta.y != px(0.) {
                // GPUI locks a pan to one axis. Avoid borrowing the whole
                // view on every vertical movement or inertial scroll tick.
                if event.touch_phase == TouchPhase::Started {
                    let _ = weak.update(cx, |s, _| {
                        s.desk.reply_swipe.target = None;
                    });
                }
                return;
            }
            let dx = f32::from(delta.x) * if message.mine { -1. } else { 1. };
            let _ = weak.update(cx, |s, cx| {
                let outcome = s.desk.reply_swipe.update(&message.id, event.touch_phase, dx);
                if outcome == Step::Ignore {
                    return;
                }
                cx.stop_propagation();
                if outcome == Step::Commit {
                    s.cancel_compose(w, cx);
                    s.compose = Compose::Reply(Arc::clone(&message));
                    s.composer.update(cx, |i, cx| i.focus(w, cx));
                }
                cx.notify();
            });
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swipe_commits_only_on_release_and_ignores_fling_and_other_messages() {
        let id = MessageId::new("message");
        let mut state = ReplySwipe::default();
        assert_eq!(state.update(&id, TouchPhase::Started, -20.), Step::Ignore);
        assert_eq!(state.update(&id, TouchPhase::Started, 25.), Step::Tracking);
        assert_eq!(state.update(&id, TouchPhase::Moved, 50.), Step::Tracking);
        assert!(state.offset(&id).unwrap().1);
        assert_eq!(state.update(&MessageId::new("other"), TouchPhase::Ended, 0.), Step::Ignore);
        assert_eq!(state.update(&id, TouchPhase::Ended, 0.), Step::Commit);
        assert!(state.offset(&id).is_none());
        assert_eq!(state.update(&id, TouchPhase::Moved, 100.), Step::Ignore);
        assert_eq!(state.update(&id, TouchPhase::Ended, 100.), Step::Ignore);
    }

    #[test]
    fn can_reply_while_stopping_momentum_from_an_earlier_scroll() {
        let id = MessageId::new("next");
        let mut swipe = ReplySwipe::default();
        assert_eq!(swipe.update(&id, TouchPhase::Started, 0.), Step::Ignore);
        assert_eq!(swipe.update(&id, TouchPhase::Moved, 65.), Step::Tracking);
        assert_eq!(swipe.update(&id, TouchPhase::Ended, 0.), Step::Commit);
    }

    #[test]
    fn catching_a_vertical_fling_preserves_scrolling() {
        let id = MessageId::new("item");
        let mut swipe = ReplySwipe::default();
        for phase in [TouchPhase::Started, TouchPhase::Moved, TouchPhase::Ended] {
            assert_eq!(swipe.update(&id, phase, 0.), Step::Ignore);
        }
        assert!(swipe.target.is_none());
    }

    #[test]
    fn reversing_or_cancelling_a_swipe_keeps_the_composer_unchanged() {
        let id = MessageId::new("item");
        let mut swipe = ReplySwipe::default();
        swipe.update(&id, TouchPhase::Started, 90.);
        swipe.update(&id, TouchPhase::Moved, -55.);
        assert_eq!(swipe.update(&id, TouchPhase::Ended, 0.), Step::Tracking);
        swipe.update(&id, TouchPhase::Started, 80.);
        assert_eq!(swipe.update(&id, TouchPhase::Cancelled, 0.), Step::Tracking);
        assert!(swipe.offset(&id).is_none());
    }
}
