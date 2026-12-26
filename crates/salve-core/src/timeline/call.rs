//! Desfecho de uma ligação que tocou: atendida, perdida ou recusada.

use matrix_sdk::ruma::UserId;
use matrix_sdk_ui::{
    eyeball_im::Vector,
    timeline::{EventTimelineItem, TimelineItem, TimelineItemContent},
};
use salve_api::CallOutcome;
use serde_json::Value;
use std::sync::Arc;

/// Quanto um toque vale quando o aviso não diz.
const LIFETIME_MS: i64 = 30_000;

fn raw(event: &EventTimelineItem) -> Option<Value> {
    serde_json::from_str(event.original_json()?.json().get()).ok()
}

/// Entrada ou saída de uma chamada: quem, e se entrou.
fn membership(event: &EventTimelineItem) -> Option<bool> {
    // Só estado: evita abrir o JSON de cada mensagem depois da ligação.
    if !matches!(event.content(), TimelineItemContent::OtherState(_)) {
        return None;
    }
    let raw = raw(event)?;
    let kind = raw["type"].as_str()?;
    matches!(kind, "org.matrix.msc3401.call.member" | "m.call.member")
        .then(|| raw["content"].as_object().is_some_and(|content| !content.is_empty()))
}

/// O desfecho e, enquanto ainda toca, até quando.
pub(super) fn outcome(
    items: &Vector<Arc<TimelineItem>>,
    ring: &EventTimelineItem,
    declined: bool,
    now_ms: i64,
) -> (CallOutcome, Option<i64>) {
    let started = (CallOutcome::Started, None);
    let caller: &UserId = ring.sender();
    let content = raw(ring).map(|raw| raw["content"].clone()).unwrap_or_default();
    // Um aviso sem toque não tem quem atender.
    if content["notification_type"] != "ring" {
        return started;
    }
    let lifetime = content["lifetime"].as_i64().unwrap_or(LIFETIME_MS).clamp(0, 2 * LIFETIME_MS);
    let until = i64::from(ring.timestamp().0).saturating_add(lifetime);
    let mut gave_up = false;
    let later =
        items.iter().filter_map(|item| item.as_event()).skip_while(|e| e.event_id() != ring.event_id());
    for event in later.skip(1) {
        // Daqui em diante é outra ligação.
        if matches!(event.content(), TimelineItemContent::RtcNotification { .. }) {
            break;
        }
        match membership(event) {
            Some(true) if event.sender() != caller => return started,
            Some(false) if event.sender() == caller => gave_up = true,
            _ => {}
        }
    }
    if declined {
        (CallOutcome::Declined, None)
    } else if !gave_up && now_ms < until {
        (CallOutcome::Started, Some(until))
    } else {
        (CallOutcome::Missed, None)
    }
}
