//! Personal Matrix content push rules. Never edit a rule owned by another client.
use crate::{
    error::{self, Result},
    session::{Session, random_hex},
};
use matrix_sdk::ruma::{
    api::client::push::{RuleKind, delete_pushrule, get_pushrules_all, set_pushrule},
    push::{Action, HighlightTweakValue, NewPatternedPushRule, NewPushRule, PatternedPushRule, Tweak},
};
use salve_api::{AlertWord, Failure, FailureKind, KeywordChange, Outcome};

const PREFIX: &str = "io.github.ctrespoo.salve.keyword.";

fn owned(rule: &PatternedPushRule) -> bool {
    !rule.default
        && rule.enabled
        && rule
            .rule_id
            .strip_prefix(PREFIX)
            .is_some_and(|id| id.len() == 24 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        && rule.actions.iter().any(Action::should_notify)
        && rule.actions.iter().any(Action::is_highlight)
}

pub(crate) async fn apply(session: &Session, change: KeywordChange) -> Result<Outcome> {
    let rules = session.client.send(get_pushrules_all::v3::Request::new()).await.map_err(error::http)?.global;
    let mut entries: Vec<_> = rules
        .content
        .into_iter()
        .filter(owned)
        .filter_map(|rule| Some((rule.rule_id, AlertWord::new(&rule.pattern)?)))
        .collect();
    match change {
        KeywordChange::Inspect => {}
        KeywordChange::Add(word) => {
            if !entries.iter().any(|(_, w)| w.same_text(word.as_str())) {
                if entries.len() >= AlertWord::LIMIT {
                    return Err(Failure::new(FailureKind::KeywordLimit, "Keyword limit reached"));
                }
                // Keep the phrase out of the URL and access logs.
                let id = format!("{PREFIX}{}", random_hex::<12>()?);
                let rule = NewPatternedPushRule::new(
                    id.clone(),
                    word.as_str().to_owned(),
                    vec![Action::Notify, Action::SetTweak(Tweak::Highlight(HighlightTweakValue::Yes))],
                );
                session
                    .client
                    .send(set_pushrule::v3::Request::new(NewPushRule::Content(rule)))
                    .await
                    .map_err(error::http)?;
                entries.insert(0, (id, word));
            }
        }
        KeywordChange::Remove(word) => {
            if let Some(i) = entries.iter().position(|(_, w)| *w == word) {
                let (id, _) = entries.remove(i);
                session
                    .client
                    .send(delete_pushrule::v3::Request::new(RuleKind::Content, id))
                    .await
                    .map_err(error::http)?;
            }
        }
    }
    Ok(Outcome::KeywordAlerts(entries.into_iter().map(|(_, w)| w).collect()))
}
