//! Track the local restart schedule and guaranteed validity of a delayed leave (MSC4140). The server
//! restarts its timer on receipt. Measuring from the send time gives a conservative deadline.

/// Delay before the server removes an unresponsive participant. The margin over the restart interval
/// accommodates variable provider delays up to ten seconds.
pub(super) const LEAVE_DELAY_MS: i64 = 16_000;
const RESTART_EVERY_MS: i64 = 4_000;
/// Limit concurrent restarts to cover the deadline without accumulating requests.
const MAX_IN_FLIGHT: u8 = 4;

#[derive(Debug)]
pub(super) struct Lease {
    /// Delayed event identifier.
    pub(super) id: String,
    /// Send time of the most recent request accepted by the server.
    confirmed_ms: i64,
    next_ms: i64,
    in_flight: u8,
}

impl Lease {
    /// `asked_ms` is the time we requested the delayed leave.
    pub(super) fn new(id: String, asked_ms: i64) -> Self {
        Self { id, confirmed_ms: asked_ms, next_ms: asked_ms, in_flight: 0 }
    }

    /// Send the next restart without waiting for earlier responses. Waiting could let the deadline expire
    /// on a slow provider.
    pub(super) fn restart_due(&mut self, now: i64) -> bool {
        if now < self.next_ms || self.in_flight >= MAX_IN_FLIGHT {
            return false;
        }
        self.next_ms = now + RESTART_EVERY_MS;
        self.in_flight += 1;
        true
    }

    pub(super) fn answered(&mut self, sent_ms: i64, accepted: bool) {
        self.in_flight = self.in_flight.saturating_sub(1);
        if accepted {
            self.confirmed_ms = self.confirmed_ms.max(sent_ms);
        }
    }

    /// A true result guarantees the deadline has yet to pass. Otherwise timing is uncertain.
    pub(super) fn alive(&self, now: i64) -> bool {
        now - self.confirmed_ms < LEAVE_DELAY_MS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each `Actor::tick` takes just over one second.
    const TICK_MS: i64 = 1_100;

    /// Time by which the join completed even on the slowest test provider.
    const JOINED_MS: i64 = 25_000;

    /// Simulate a server where request `n` experiences `delay(n)` on its outbound and return paths. Report
    /// any leave or loss of certainty before `until`.
    fn simulate(until: i64, delay: impl Fn(u64) -> (i64, i64)) -> (Option<i64>, Option<i64>) {
        let mut used = 0;
        let mut next = || {
            used += 1;
            delay(used)
        };
        let (up, down) = next();
        let mut lease = None;
        let mut fires_at = up + LEAVE_DELAY_MS;
        // In-flight restarts by server arrival, response arrival and send time.
        let mut travelling: Vec<(Option<i64>, i64, i64)> = Vec::new();
        let mut doubted = None;
        let mut tick = 0;
        for now in 0..until {
            for (arrives, ..) in &mut travelling {
                if arrives.is_some_and(|at| at <= now) {
                    if now >= fires_at {
                        return (Some(fires_at), doubted);
                    }
                    *arrives = None;
                    fires_at = now + LEAVE_DELAY_MS;
                }
            }
            if now >= fires_at {
                return (Some(fires_at), doubted);
            }
            if now == up + down {
                lease = Some(Lease::new("id".into(), 0));
            }
            let Some(lease) = &mut lease else { continue };
            travelling.retain(|&(_, answer, sent)| {
                if answer <= now {
                    lease.answered(sent, true);
                }
                answer > now
            });
            if now >= tick {
                tick = now + TICK_MS;
                if lease.restart_due(now) {
                    let (up, down) = next();
                    travelling.push((Some(now + up), now + up + down, now));
                }
            }
            if now >= JOINED_MS && !lease.alive(now) {
                doubted.get_or_insert(now);
            }
        }
        (None, doubted)
    }

    /// Values from 0 through `max` without a short repeating pattern.
    fn noise(n: u64, max: i64) -> i64 {
        (n.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 33) as i64 % (max + 1)
    }

    #[test]
    fn presence_holds_under_a_slow_provider() {
        // Long enough for many restarts at every delay.
        const UNTIL_MS: i64 = 5 * 60 * 1000;
        for delay in [0, 1_500, 4_000, 10_000] {
            // Delay outbound traffic, inbound traffic or both.
            assert_eq!(simulate(UNTIL_MS, |_| (delay, 0)), (None, None), "outbound delay {delay}");
            assert_eq!(simulate(UNTIL_MS, |_| (0, delay)), (None, None), "return delay {delay}");
            assert_eq!(simulate(UNTIL_MS, |_| (delay / 2, delay / 2)), (None, None), "{delay}");
        }
        // Vary each request's total latency up to ten seconds.
        assert_eq!(simulate(UNTIL_MS, |n| (noise(n, 10_000), 0)), (None, None));
        assert_eq!(simulate(UNTIL_MS, |n| (noise(n, 5_000), noise(n + 7_919, 5_000))), (None, None));
    }

    #[test]
    fn a_stalled_provider_stops_being_trusted() {
        // Requests stop arriving after 30 seconds.
        let (fired, doubted) = simulate(120_000, |n| if n < 8 { (100, 100) } else { (600_000, 0) });
        let (fired, doubted) = (fired.expect("fired"), doubted.expect("doubted"));
        // Report uncertainty before the server removes the membership.
        assert!(doubted <= fired, "{doubted} {fired}");
    }

    #[test]
    fn restarts_do_not_pile_up() {
        let mut lease = Lease::new("id".into(), 0);
        let sent = (0..100).filter(|step| lease.restart_due(step * 1_000)).count();
        assert_eq!(sent, usize::from(MAX_IN_FLIGHT));
        lease.answered(0, true);
        assert!(lease.restart_due(100_000));
    }
}
