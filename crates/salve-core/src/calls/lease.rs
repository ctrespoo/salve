//! A saída adiada (MSC4140) vista daqui: quando empurrá-la e até quando ela com certeza não
//! disparou. O servidor recomeça o prazo quando o reinício chega, o que só acontece depois de ele
//! sair daqui; por isso o prazo conta do envio.

/// Prazo após o qual o servidor remove a participação de quem sumiu. A folga sobre o intervalo dos
/// reinícios cobre um provedor que leva 10 s para responder, com a demora variando.
pub(super) const LEAVE_DELAY_MS: i64 = 16_000;
const RESTART_EVERY_MS: i64 = 4_000;
/// Reinícios sem resposta ao mesmo tempo: o bastante para cobrir o prazo sem acumular pedidos.
const MAX_IN_FLIGHT: u8 = 4;

#[derive(Debug)]
pub(super) struct Lease {
    /// Identificador do evento adiado.
    pub(super) id: String,
    /// Envio do último pedido que o servidor aceitou.
    confirmed_ms: i64,
    next_ms: i64,
    in_flight: u8,
}

impl Lease {
    /// `asked_ms`: quando a saída foi pedida.
    pub(super) fn new(id: String, asked_ms: i64) -> Self {
        Self { id, confirmed_ms: asked_ms, next_ms: asked_ms, in_flight: 0 }
    }

    /// Hora de mandar mais um reinício. Não espera os anteriores responderem: com o provedor lento,
    /// o prazo venceria entre um e outro.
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

    /// O prazo não pode ter vencido. `false`: não se sabe.
    pub(super) fn alive(&self, now: i64) -> bool {
        now - self.confirmed_ms < LEAVE_DELAY_MS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Passos de `Actor::tick`, um pouco mais de um segundo cada.
    const TICK_MS: i64 = 1_100;

    /// Quando a entrada já terminou, mesmo no provedor mais lento.
    const JOINED_MS: i64 = 25_000;

    /// Simula o servidor e um provedor em que o pedido `n` demora `delay(n)` na ida e na volta. Devolve
    /// quando a saída disparou e quando a presença deixou de ser certa, se aconteceu antes de `until`.
    fn simulate(until: i64, delay: impl Fn(u64) -> (i64, i64)) -> (Option<i64>, Option<i64>) {
        let mut used = 0;
        let mut next = || {
            used += 1;
            delay(used)
        };
        let (up, down) = next();
        let mut lease = None;
        let mut fires_at = up + LEAVE_DELAY_MS;
        // Reinícios a caminho: chegada ao servidor, chegada da resposta e envio.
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

    /// Entre 0 e `max`, sem repetir um padrão curto.
    fn noise(n: u64, max: i64) -> i64 {
        (n.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 33) as i64 % (max + 1)
    }

    #[test]
    fn presence_holds_under_a_slow_provider() {
        const HOUR: i64 = 60 * 60 * 1000;
        for delay in [0, 1_500, 4_000, 10_000] {
            // Demora na ida, na volta e dividida.
            assert_eq!(simulate(HOUR, |_| (delay, 0)), (None, None), "ida de {delay}");
            assert_eq!(simulate(HOUR, |_| (0, delay)), (None, None), "volta de {delay}");
            assert_eq!(simulate(HOUR, |_| (delay / 2, delay / 2)), (None, None), "{delay}");
        }
        // Variação: cada pedido leva um tempo, até 10 s no total.
        assert_eq!(simulate(HOUR, |n| (noise(n, 10_000), 0)), (None, None));
        assert_eq!(simulate(HOUR, |n| (noise(n, 5_000), noise(n + 7_919, 5_000))), (None, None));
    }

    #[test]
    fn a_stalled_provider_stops_being_trusted() {
        // Depois de 30 s os pedidos deixam de chegar.
        let (fired, doubted) = simulate(120_000, |n| if n < 8 { (100, 100) } else { (600_000, 0) });
        let (fired, doubted) = (fired.expect("dispara"), doubted.expect("desconfia"));
        // A dúvida vem antes de o servidor remover, nunca depois.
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
