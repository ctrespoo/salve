//! Route clicks from the operating system back to the current account.
//! Only an opaque number crosses the platform boundary.

use super::*;
use std::collections::VecDeque;

const MAX_ALERTS: usize = 20;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Target {
    pub room: RoomId,
    pub event: Option<EventId>,
    pub thread: Option<EventId>,
}

#[derive(Default)]
pub(super) struct Alerts {
    unread: u32,
    pub direct_unread: u32,
    previous_badge: Option<AppBadge>,
    next: u32,
    shown: VecDeque<(NotificationId, Target)>,
}

pub(super) fn count_for_badge(mode: NotifyMode, unread: u32, mentions: u32) -> u32 {
    match mode {
        NotifyMode::Muted => 0,
        NotifyMode::MentionsOnly => mentions,
        NotifyMode::All => unread.max(mentions),
    }
}

impl Alerts {
    pub(super) fn update_unread(&mut self, rooms: &[Arc<Room>]) {
        // The title bar is painted on every frame. Count once per inbox
        // snapshot, after the core has distinguished channels from DMs.
        self.unread = 0;
        self.direct_unread = 0;
        for room in rooms {
            if room.membership == Membership::Joined {
                self.unread =
                    self.unread.saturating_add(count_for_badge(room.notify, room.unread, room.mentions));
            }
            if room.kind.is_direct() && room.notify != NotifyMode::Muted {
                let count = room.unread.max(room.mentions).max(u32::from(room.marked_unread));
                self.direct_unread = self.direct_unread.saturating_add(count);
            }
        }
    }

    pub(super) fn remember(&mut self, target: Target) -> NotificationId {
        self.next = self.next.wrapping_add(1).max(1);
        let id = NotificationId::new(self.next).unwrap_or(NotificationId::FIRST);
        if self.shown.len() >= MAX_ALERTS {
            self.shown.pop_front();
        }
        self.shown.push_back((id, target));
        id
    }

    fn take(&mut self, id: NotificationId) -> Option<Target> {
        let index = self.shown.iter().position(|(token, _)| *token == id)?;
        self.shown.remove(index).map(|(_, target)| target)
    }

    pub(super) fn clear(&mut self) {
        // Keep the monotonically advancing counter so a delayed click from
        // the previous account can never select the next account's first chat.
        self.unread = 0;
        self.direct_unread = 0;
        self.shown.clear();
    }
}

impl Salve {
    pub(super) fn refresh_badge(&mut self, w: &mut Window) {
        let badge = if self.quiet_now() {
            AppBadge::Paused
        } else if self.show_badge && self.account().is_some() && !self.sharing_privately() {
            std::num::NonZeroU32::new(self.alerts.unread).map_or(AppBadge::Clear, AppBadge::Unread)
        } else {
            AppBadge::Clear
        };
        if self.alerts.previous_badge == Some(badge) {
            return;
        }
        self.alerts.previous_badge = Some(badge);
        match badge {
            AppBadge::Unread(total) => w.set_window_title(&format!("({total}) Salve")),
            AppBadge::Clear | AppBadge::Paused => w.set_window_title("Salve"),
        }
        self.platform.set_app_badge(badge);
    }

    pub(super) fn handle_alert_click(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(id) = self.platform.take_notification() else { return };
        let Some(target) = self.alerts.take(id) else { return };
        // The platform still raises the window. Keep security prompts,
        // incoming call choices, recordings and open forms intact.
        if self.dialog.is_some()
            || self.recorder.is_some()
            || self.recording_pending.is_some()
            || self.account().is_none()
        {
            return;
        }
        self.open_alert_target(target, w, cx);
    }

    pub(super) fn open_alert_target(&mut self, target: Target, w: &mut Window, cx: &mut Cx) {
        if !self.room(&target.room).is_some_and(|room| room.membership == Membership::Joined) {
            return;
        }
        self.close_panel();
        self.choose_destination(target.room.clone(), w, cx);
        if let Some(root) = target.thread {
            self.show_discussion(ThreadId { room: target.room, root }, w, cx);
        } else if let Some(event) = target.event {
            self.jump(event);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unread_counter_observes_room_alert_settings_without_double_counting() {
        assert_eq!(count_for_badge(NotifyMode::All, 7, 2), 7);
        assert_eq!(count_for_badge(NotifyMode::All, 0, 2), 2);
        assert_eq!(count_for_badge(NotifyMode::MentionsOnly, 7, 2), 2);
        assert_eq!(count_for_badge(NotifyMode::Muted, 7, 2), 0);
    }

    fn target(room: &str) -> Target {
        Target { room: RoomId::new(room), event: None, thread: None }
    }

    #[test]
    fn clicks_are_single_use_bounded_and_do_not_cross_sessions() {
        let mut alerts = Alerts::default();
        let old = alerts.remember(target("a"));
        let first = alerts.remember(target("b"));
        let second = alerts.remember(target("c"));
        assert_eq!(alerts.take(first), Some(target("b")));
        assert!(alerts.take(first).is_none());
        alerts.clear();
        let current = alerts.remember(target("d"));
        assert_ne!(current, old);
        assert!(alerts.take(old).is_none());
        assert!(alerts.take(second).is_none());
        for _ in 0..MAX_ALERTS {
            alerts.remember(target("e"));
        }
        assert!(alerts.take(current).is_none());
        assert_eq!(alerts.shown.len(), MAX_ALERTS);
    }
}
