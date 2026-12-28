//! Edit personal keyword notifications on the Matrix account.
use super::*;

impl Salve {
    pub(super) fn load_keywords(&mut self) {
        self.error = None;
        self.request(Command::KeywordAlerts(KeywordChange::Inspect), Pending::Keywords);
    }

    pub(super) fn add_keyword(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(words) = self.form.keywords.as_deref() else { return };
        let Some(word) = AlertWord::new(&self.value(Field::Keyword, cx)) else { return };
        if words.len() >= AlertWord::LIMIT || words.iter().any(|w| w.same_text(word.as_str())) {
            return;
        }
        self.submit_form(Command::KeywordAlerts(KeywordChange::Add(word)), w, cx);
    }

    pub(super) fn keyword_editor(&self, cx: &App) -> Div {
        let p = self.p;
        let t = self.t;
        let mut body = col().gap_3().child(self.hint(t.keyword_help));
        let Some(items) = self.form.keywords.as_deref() else {
            if self.error.is_some() {
                return body.child(self.btn("rotate-ccw", t.retry, |s, _, _| s.load_keywords()));
            }
            return body.child(self.hint(t.loading));
        };
        let value = self.value(Field::Keyword, cx);
        let text = value.trim();
        let valid = AlertWord::valid(text);
        let duplicate = items.iter().any(|word| word.same_text(text));
        if items.len() < AlertWord::LIMIT {
            body = body.child(
                row()
                    .items_end()
                    .gap_2()
                    .child(fill().child(self.field(Field::Keyword, "bell", t.keyword_label)))
                    .child(
                        self.primary("plus", t.keyword_add, Self::add_keyword)
                            .when(!valid || duplicate, |d| d.opacity(0.5).cursor_default()),
                    ),
            );
            if !text.is_empty() && !valid {
                body = body.child(label(
                    t.keyword_invalid.replace("{}", &AlertWord::MAX_CHARS.to_string()),
                    14.,
                    p.bad,
                ));
            } else if duplicate {
                body = body.child(self.hint(t.keyword_duplicate));
            }
        } else {
            body = body.child(self.hint(t.keyword_limit.replace("{}", &AlertWord::LIMIT.to_string())));
        }
        body = body.child(self.hint(t.keyword_privacy));
        if !items.is_empty() {
            body = body.child(line(p.line)).child(self.section(t.keyword_list));
        }
        for (index, word) in items.iter().enumerate() {
            let target = word.clone();
            body = body.child(
                row()
                    .gap_2()
                    .pl_3()
                    .pr_1()
                    .py_1()
                    .rounded(px(12.))
                    .bg(rgb(p.panel))
                    .child(bold(word.as_str().to_owned(), 15., p.fg).flex_1().min_w_0().truncate())
                    .child(
                        self.tool(
                            "trash-2",
                            t.keyword_remove.replace("{}", word.as_str()),
                            move |s, w, cx| {
                                s.submit_form(
                                    Command::KeywordAlerts(KeywordChange::Remove(target.clone())),
                                    w,
                                    cx,
                                );
                            },
                        )
                        .id(("remove-keyword", index)),
                    ),
            );
        }
        body
    }
}
