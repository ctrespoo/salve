//! Polls are message content. A ballot contains option IDs, never display labels.
use std::sync::Arc;

/// A poll to send. Salve creates 2–10 choices and accepts up to 20 from other clients.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewPoll {
    pub question: Arc<str>,
    pub options: Vec<Arc<str>>,
    pub multiple: bool,
    pub hide_results: bool,
}

/// Issues the composer can explain before sending anything.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PollIssue {
    Question,
    Options,
    Duplicate,
}

impl NewPoll {
    pub const MAX_OPTIONS: usize = 10;
    pub const QUESTION_LIMIT: usize = 255;
    pub const OPTION_LIMIT: usize = 100;

    /// # Errors
    /// Returns the first invalid question, option or repeated choice.
    pub fn validate(&self) -> Result<(), PollIssue> {
        fn valid(s: &str, max: usize) -> bool {
            !s.is_empty() && s.chars().count() <= max && !s.contains(char::is_control)
        }
        if !valid(self.question.trim(), Self::QUESTION_LIMIT) {
            return Err(PollIssue::Question);
        }
        if !(2..=Self::MAX_OPTIONS).contains(&self.options.len()) {
            return Err(PollIssue::Options);
        }
        let mut seen = std::collections::HashSet::new();
        for option in &self.options {
            let value = option.trim();
            if !valid(value, Self::OPTION_LIMIT) {
                return Err(PollIssue::Options);
            }
            if !seen.insert(value.to_lowercase()) {
                return Err(PollIssue::Duplicate);
            }
        }
        Ok(())
    }
}

/// The caller's selection and, if disclosed, each choice's tally.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PollOption {
    pub id: Arc<str>,
    pub text: Arc<str>,
    pub selected: bool,
    pub votes: Option<u32>,
}

/// Results compiled by the Matrix SDK at the latest known revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Poll {
    pub question: Arc<str>,
    pub options: Arc<[PollOption]>,
    pub max_selections: usize,
    pub closed: bool,
    /// Unique voters across all options. Hidden while an undisclosed poll is open.
    pub voters: Option<u32>,
}

impl Poll {
    /// Empty selections retract a previous ballot.
    pub fn accepts(&self, selected: &[Arc<str>]) -> bool {
        !self.closed
            && selected.len() <= self.max_selections
            && selected.iter().enumerate().all(|(i, id)| {
                !selected[..i].contains(id) && self.options.iter().any(|option| option.id == *id)
            })
    }

    /// Toggle an option. A single-choice vote automatically replaces the previous one.
    pub fn toggle(&self, id: &str) -> Option<Vec<Arc<str>>> {
        if self.closed {
            return None;
        }
        let choice = self.options.iter().find(|o| o.id.as_ref() == id)?;
        let mut selected = Vec::new();
        if self.max_selections > 1 {
            selected.extend(
                self.options.iter().filter(|o| o.selected && o.id != choice.id).map(|o| Arc::clone(&o.id)),
            );
        }
        if !choice.selected {
            if selected.len() >= self.max_selections {
                return None;
            }
            selected.push(Arc::clone(&choice.id));
        }
        Some(selected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_checks_counts_names_and_lengths() {
        let mut poll = NewPoll {
            question: "Beach?".into(),
            options: vec!["Yes".into(), "No".into()],
            multiple: false,
            hide_results: false,
        };
        assert_eq!(poll.validate(), Ok(()));
        poll.question = "  ".into();
        assert_eq!(poll.validate(), Err(PollIssue::Question));
        poll.question = "🌴".repeat(NewPoll::QUESTION_LIMIT).into();
        poll.options[1] = " yEs ".into();
        assert_eq!(poll.validate(), Err(PollIssue::Duplicate));
        poll.options[1] = "x".repeat(NewPoll::OPTION_LIMIT + 1).into();
        assert_eq!(poll.validate(), Err(PollIssue::Options));
        poll.options.pop();
        assert_eq!(poll.validate(), Err(PollIssue::Options));
    }

    #[test]
    fn ballots_replace_toggle_retract_and_reject_invalid_choices() {
        let mut poll = Poll {
            question: "When?".into(),
            options: ["a", "b", "c"]
                .map(|id| PollOption { id: id.into(), text: id.into(), selected: id == "a", votes: None })
                .into(),
            max_selections: 1,
            closed: false,
            voters: None,
        };
        assert!(poll.toggle("a").unwrap().is_empty());
        assert_eq!(poll.toggle("b").unwrap(), vec![Arc::<str>::from("b")]);
        assert!(poll.toggle("d").is_none());
        assert!(!poll.accepts(&["b".into(), "c".into()]));
        assert!(!poll.accepts(&["d".into()]));
        poll.max_selections = 2;
        assert_eq!(poll.toggle("b").unwrap().len(), 2);
        assert!(!poll.accepts(&["b".into(), "b".into()]));
        Arc::make_mut(&mut poll.options)[1].selected = true;
        assert!(poll.toggle("c").is_none());
        poll.closed = true;
        assert!(!poll.accepts(&[]));
        assert!(poll.toggle("b").is_none());
    }
}
