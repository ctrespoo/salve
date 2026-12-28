//! Local notification pause, independent of what the Matrix account reports.

use super::*;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Quiet {
    #[default]
    Off,
    Until(i64),
    Manual,
}

impl Quiet {
    pub(super) fn restore(value: Option<&str>, now: i64) -> Self {
        match value {
            Some("manual") => Self::Manual,
            Some(value) => value
                .parse::<i64>()
                .ok()
                .filter(|at| *at > now && *at <= now.saturating_add(8 * 3_600_000))
                .map_or(Self::Off, Self::Until),
            None => Self::Off,
        }
    }

    fn active(self, now: i64) -> bool {
        match self {
            Self::Off => false,
            Self::Until(end) => end > now,
            Self::Manual => true,
        }
    }
}

impl Salve {
    pub(super) fn quiet_now(&self) -> bool {
        self.quiet.active(self.platform.now_ms())
    }

    pub(super) fn refresh_quiet(&mut self, cx: &mut Cx) {
        if self.platform.take_quiet_toggle() {
            let next = if self.quiet_now() {
                Quiet::Off
            } else {
                Quiet::Until(self.platform.now_ms().saturating_add(3_600_000))
            };
            self.set_quiet(next);
            cx.notify();
        }
        if matches!(self.quiet, Quiet::Until(_)) && !self.quiet_now() {
            self.set_quiet(Quiet::Off);
            cx.notify();
        }
    }

    fn set_quiet(&mut self, quiet: Quiet) {
        self.quiet = quiet;
        match quiet {
            Quiet::Manual => self.save_preference("quiet", "manual"),
            Quiet::Until(end) => self.save_preference("quiet", &end.to_string()),
            Quiet::Off => self.save_preference("quiet", ""),
        }
        self.ringing();
    }

    pub(super) fn quiet_label(&self) -> String {
        let t = self.t;
        match self.quiet {
            Quiet::Off => t.do_not_disturb.into(),
            Quiet::Manual => t.dnd_active.into(),
            Quiet::Until(end) => {
                let time = self.time(end);
                if self.local_day(end) == self.local_day(self.platform.now_ms()) {
                    t.dnd_until.replace("{}", &time)
                } else {
                    format!("{} · {}", t.do_not_disturb, t.dnd_tomorrow.replace("{}", &time))
                }
            }
        }
    }

    pub(super) fn quiet_view(&self) -> Div {
        let t = self.t;
        let mut d = col().gap_2().child(self.hint(t.dnd_hint).mb_2());
        if self.quiet_now() {
            d = d
                .child(bold(self.quiet_label(), 15., self.p.accent))
                .child(
                    self.btn("bell", t.dnd_end, |s, w, cx| {
                        s.set_quiet(Quiet::Off);
                        s.close(w, cx)
                    })
                    .self_start(),
                )
                .child(self.rule());
        }
        for (label, minutes) in [(t.dnd_half, 30), (t.dnd_hour, 60), (t.dnd_eight, 480)] {
            d = d.child(self.menu("clock", label, move |s, w, cx| {
                s.set_quiet(Quiet::Until(s.platform.now_ms().saturating_add(minutes * 60_000)));
                s.close(w, cx)
            }));
        }
        d.child(self.menu("bell-off", t.dnd_until_resumed, |s, w, cx| {
            s.set_quiet(Quiet::Manual);
            s.close(w, cx)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expired_and_corrupt_settings_cannot_silence_future_messages() {
        let start = 10_000;
        for value in [None, Some(""), Some("bad"), Some("9999"), Some("10000"), Some("9223372036854775807")] {
            assert!(Quiet::restore(value, start) == Quiet::Off);
        }
        let limited = Quiet::restore(Some("25000"), start);
        assert!(limited.active(24999));
        assert!(!limited.active(25000));
        assert!(Quiet::restore(Some("manual"), start).active(i64::MAX));
    }
}
