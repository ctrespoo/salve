//! Matrix cursors point to the next page. Keep earlier tokens locally and
//! advance only when the server has returned a replacement page.

use super::*;

#[derive(Clone, Copy)]
pub(super) enum Step {
    First,
    Current,
    Next,
    Previous,
}

pub(super) struct Pages<T> {
    pub items: Option<Arc<[T]>>,
    pub next: Option<Arc<str>>,
    cursors: Vec<Arc<str>>,
}

impl<T> Default for Pages<T> {
    fn default() -> Self {
        Self { items: None, next: None, cursors: Vec::new() }
    }
}

impl<T> Pages<T> {
    pub fn index(&self) -> usize {
        self.cursors.len()
    }

    pub fn cursor(&self, step: Step) -> Option<Arc<str>> {
        match step {
            Step::First => None,
            Step::Current => self.cursors.last().cloned(),
            Step::Previous => self.cursors.iter().rev().nth(1).cloned(),
            Step::Next => self.next.clone(),
        }
    }

    pub fn update(&mut self, step: Step, items: Arc<[T]>, next: Option<Arc<str>>) {
        match step {
            Step::First => self.cursors.clear(),
            Step::Current => {}
            Step::Next => {
                if let Some(cursor) = self.next.take() {
                    self.cursors.push(cursor);
                }
            }
            Step::Previous => {
                self.cursors.pop();
            }
        }
        self.items = Some(items);
        self.next = next.filter(|token| !token.is_empty() && !self.cursors.contains(token));
    }
}

impl Salve {
    /// Buttons to the previous and next pages, or nothing for a single page.
    pub(super) fn pager<T>(
        &self,
        pages: &Pages<T>,
        [previous, next]: [&'static str; 2],
        load: impl Fn(&mut Salve, Step, &mut Cx) + Copy + 'static,
    ) -> Option<Div> {
        let back = pages.index() > 0;
        let more = pages.next.is_some();
        (back || more).then(|| {
            row()
                .flex_wrap()
                .justify_between()
                .when(back, |d| {
                    d.child(self.btn("arrow-left", previous, move |s, _, cx| load(s, Step::Previous, cx)))
                })
                .when(more, |d| {
                    d.child(self.btn("arrow-right", next, move |s, _, cx| load(s, Step::Next, cx)))
                })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_committed_on_success_and_cyclic_tokens_stop() {
        let mut pages = Pages::default();
        pages.update(Step::First, Arc::from([1]), Some("a".into()));
        assert_eq!(pages.cursor(Step::Next).as_deref(), Some("a"));
        assert_eq!(pages.index(), 0);
        pages.update(Step::Next, Arc::from([2]), Some("b".into()));
        assert_eq!(pages.cursor(Step::Current).as_deref(), Some("a"));
        pages.update(Step::Current, Arc::from([2]), Some("b".into()));
        assert_eq!(pages.index(), 1);
        pages.update(Step::Next, Arc::from([3]), Some("a".into()));
        assert!(pages.next.is_none());
        assert_eq!(pages.cursor(Step::Previous).as_deref(), Some("a"));
        pages.update(Step::Previous, Arc::from([2]), Some("b".into()));
        assert!(pages.cursor(Step::Previous).is_none());
        pages.update(Step::First, Arc::from([1]), None);
        assert_eq!(pages.index(), 0);
    }
}
