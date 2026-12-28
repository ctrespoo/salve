//! Literal keyword alerts, stored in Matrix content push rules.
use std::{fmt, sync::Arc};

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct AlertWord(Arc<str>);

impl AlertWord {
    pub const MAX_CHARS: usize = 50;
    pub const LIMIT: usize = 32;

    /// Matrix uses glob patterns. Offer literal words and phrases only.
    pub fn new(text: &str) -> Option<Self> {
        let value = text.trim();
        Self::valid(value).then(|| Self(value.into()))
    }

    pub fn valid(value: &str) -> bool {
        !value.is_empty()
            && value.len() <= Self::MAX_CHARS * 4
            && value.chars().count() <= Self::MAX_CHARS
            && value.chars().any(char::is_alphanumeric)
            && !value.contains(['*', '?', '\\', '[', ']'])
            && crate::ProfileStyle::valid_bio(value)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn same_text(&self, value: &str) -> bool {
        self.as_str().eq_ignore_ascii_case(value)
            || self
                .as_str()
                .chars()
                .flat_map(char::to_lowercase)
                .eq(value.chars().flat_map(char::to_lowercase))
    }
}

impl fmt::Debug for AlertWord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AlertWord(..)")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeywordChange {
    Inspect,
    Add(AlertWord),
    Remove(AlertWord),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_phrases_are_bounded_and_omitted_from_debug_output() {
        for text in ["", "*", "event?", "[ab]", "ab\\cd", "something\nelse", "\u{202e}rtl", &"a".repeat(51)] {
            assert!(AlertWord::new(text).is_none());
        }
        let phrase = AlertWord::new("  Música ao vivo  ").unwrap();
        assert!(phrase.same_text("música AO VIVO"));
        assert!(!phrase.same_text("música"));
        assert_eq!(phrase.as_str(), "Música ao vivo");
        assert!(!format!("{phrase:?}").contains(phrase.as_str()));
        assert!(AlertWord::new(&"語".repeat(50)).is_some());
    }
}
