//! Calendar navigation uses device-local days. Only the final selection
//! triggers a Matrix lookup. Cancelling also discards any pending response.
use super::*;
use chrono::{Datelike, Days, Months, NaiveDate};

const DAY: i64 = 86_400_000;

#[derive(Clone)]
pub(super) struct Picker {
    room: RoomId,
    today: NaiveDate,
    selected: NaiveDate,
    state: State,
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Picking,
    Loading,
    Empty,
    Unsupported,
}

/// Find the first instant of this civil day. The offset at UTC midnight
/// can be wrong, and a clock change can skip midnight entirely.
fn start_ms(day: NaiveDate, offset: impl Fn(i64) -> i32) -> u64 {
    let target = i64::from(day.to_epoch_days()) * DAY;
    let (mut low, mut high) = ((target - DAY).max(0), target + DAY);
    while low < high {
        let mid = low + (high - low) / 2;
        if mid + i64::from(offset(mid)) * 60_000 < target {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    low as u64
}

pub(super) fn short_date(date: NaiveDate, lang: Language) -> String {
    let (year, month, day) = (date.year(), date.month(), date.day());
    match lang.date_order() {
        salve_i18n::DateOrder::MonthFirst => format!("{month}/{day}/{year}"),
        salve_i18n::DateOrder::DayFirst => format!("{day:02}/{month:02}/{year}"),
        salve_i18n::DateOrder::YearFirst => format!("{year}-{month:02}-{day:02}"),
    }
}

fn month_name(t: &Texts, date: NaiveDate) -> &'static str {
    [
        t.month_january,
        t.month_february,
        t.month_march,
        t.month_april,
        t.month_may,
        t.month_june,
        t.month_july,
        t.month_august,
        t.month_september,
        t.month_october,
        t.month_november,
        t.month_december,
    ][date.month0() as usize]
}

impl Picker {
    fn shift(&self, months: i32) -> Option<NaiveDate> {
        let count = Months::new(months.unsigned_abs());
        let next = if months < 0 {
            self.selected.checked_sub_months(count)?
        } else {
            self.selected.checked_add_months(count)?
        };
        let date = next.min(self.today);
        (date.to_epoch_days() >= 0 && date != self.selected).then_some(date)
    }
}

impl Salve {
    pub(super) fn show_calendar(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(room) = self.chat.clone() else { return };
        let days = self.local_day(self.platform.now_ms());
        let Some(today) = i32::try_from(days).ok().and_then(NaiveDate::from_epoch_days) else { return };
        self.show(Dialog::Calendar(Picker { room, today, selected: today, state: State::Picking }), w, cx);
    }

    fn select_day(&mut self, date: NaiveDate) {
        let Some(Dialog::Calendar(view)) = &mut self.dialog else { return };
        if date > view.today || date.to_epoch_days() < 0 {
            return;
        }
        view.selected = date;
        view.state = State::Picking;
        self.requests.pending.get_mut().retain(|_, op| !matches!(op, Pending::Date));
        self.error = None;
    }

    fn go_to_day(&mut self) {
        let Some(Dialog::Calendar(view)) = &mut self.dialog else { return };
        if view.state == State::Loading || self.chat.as_ref() != Some(&view.room) {
            return;
        }
        view.state = State::Loading;
        self.error = None;
        let timestamp_ms = start_ms(view.selected, |ms| self.platform.utc_offset_minutes(ms));
        let room = view.room.clone();
        self.request(Command::FindByDate { room, timestamp_ms }, Pending::Date);
    }

    pub(super) fn calendar_key(&mut self, key: &str, w: &Window) -> bool {
        let Some(Dialog::Calendar(view)) = &self.dialog else { return false };
        let day = view.selected;
        let next = match key {
            "left" => day.checked_sub_days(Days::new(1)),
            "right" => day.checked_add_days(Days::new(1)),
            "up" => day.checked_sub_days(Days::new(7)),
            "down" => day.checked_add_days(Days::new(7)),
            "pageup" => view.shift(-1),
            "pagedown" => view.shift(1),
            "end" => Some(view.today),
            "enter" if self.layer.is_focused(w) => {
                self.go_to_day();
                return true;
            }
            _ => return false,
        };
        if let Some(next) = next {
            self.select_day(next);
        }
        true
    }

    pub(super) fn calendar_result(
        &mut self,
        event: Result<Option<EventId>, FailureKind>,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        let Some(Dialog::Calendar(view)) = &mut self.dialog else { return };
        if self.chat.as_ref() != Some(&view.room) {
            self.close(w, cx);
            return;
        }
        match event {
            Ok(Some(id)) => {
                self.close(w, cx);
                self.close_panel();
                self.jump(id);
            }
            Ok(None) => view.state = State::Empty,
            Err(FailureKind::ProviderUnsupported) => view.state = State::Unsupported,
            Err(e) => {
                view.state = State::Picking;
                self.error = Some(e);
            }
        }
    }

    pub(super) fn calendar_view(&self, view: &Picker) -> Div {
        let t = self.t;
        let p = self.p;
        let selected = view.selected;
        let Some(first) = selected.with_day(1) else { return self.hint(t.missing) };
        let start = first.weekday().num_days_from_sunday();
        let arrow = |delta: i32, title: &'static str| {
            let symbol = if delta < 0 { "chevron-left" } else { "chevron-right" };
            if let Some(next) = view.shift(delta) {
                center().child(self.tool(symbol, title, move |s, _, _| s.select_day(next)).size(px(30.)))
            } else {
                center().size(px(30.)).opacity(0.35).child(icon(symbol, 20., p.sub))
            }
        };
        let mut grid = col()
            .gap_1()
            .child(
                row()
                    .gap_1()
                    .child(arrow(-1, t.prev_month))
                    .child(
                        bold(month_name(t, selected), 15., p.fg).min_w_0().flex_1().text_center().truncate(),
                    )
                    .child(arrow(1, t.next_month))
                    .child(arrow(-12, t.prev_year))
                    .child(bold(selected.year().to_string(), 15., p.fg))
                    .child(arrow(12, t.next_year)),
            )
            .child(
                row().my_1().children(
                    [
                        t.weekday_sun,
                        t.weekday_mon,
                        t.weekday_tue,
                        t.weekday_wed,
                        t.weekday_thu,
                        t.weekday_fri,
                        t.weekday_sat,
                    ]
                    .map(|name| label(name, 12., p.sub).min_w_0().flex_1().truncate().text_center()),
                ),
            );
        for week in 0..6 {
            let mut days = row();
            let mut any = false;
            for weekday in 0..7 {
                let pos = week * 7 + weekday;
                let mut cell = center().min_w_0().flex_1().h(px(34.));
                if pos >= start
                    && let Some(date) = first.with_day(pos - start + 1)
                {
                    any = true;
                    let current = date == selected;
                    let number = date.day().to_string();
                    cell = if date > view.today {
                        cell.child(label(number, 14., p.sub).opacity(0.48))
                    } else {
                        cell.child(
                            self.interactive(
                                format!("calendar-{date}"),
                                short_date(date, self.lang),
                                move |s, _, _| s.select_day(date),
                            )
                            .justify_center()
                            .size(px(33.))
                            .rounded_full()
                            .when(current, |d| d.bg(rgb(SUN)))
                            .when(!current, |d| d.hover(move |d| d.bg(rgb(p.hover))))
                            .when(date == view.today && !current, |d| {
                                d.border_1().border_color(rgb(p.accent))
                            })
                            .child(bold(
                                number,
                                14.,
                                if current { INK } else { p.fg },
                            )),
                        )
                    };
                }
                days = days.child(cell);
            }
            if any {
                grid = grid.child(days);
            }
        }
        let today = view.today;
        let tip = match view.state {
            State::Picking => t.date_tip,
            State::Loading => t.searching_history,
            State::Empty => t.date_empty,
            State::Unsupported => t.date_unsupported,
        };
        col().gap_3().child(grid).child(self.hint(tip)).child(
            row()
                .gap_2()
                .justify_between()
                .flex_wrap()
                .child(self.btn("clock", t.today, move |s, _, _| s.select_day(today)))
                .child(
                    self.primary("arrow-right", short_date(selected, self.lang), |s, _, _| s.go_to_day())
                        .when(view.state == State::Loading, |d| d.opacity(0.68)),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn midnight_uses_the_local_offset_and_handles_missing_hours() {
        let date = NaiveDate::from_ymd_opt(2024, 2, 29).unwrap();
        let utc = i64::from(date.to_epoch_days()) * DAY;
        assert_eq!(start_ms(date, |_| -180), (utc + 10_800_000) as u64);
        assert_eq!(start_ms(date, |_| 345), (utc - 20_700_000) as u64);
        let change = utc + 3 * 3_600_000;
        assert_eq!(start_ms(date, |ms| if ms < change { -180 } else { -120 }), change as u64);
    }

    #[test]
    fn month_navigation_clamps_leap_days_and_cannot_select_the_future() {
        let mut view = Picker {
            room: RoomId::new("!room:test"),
            today: NaiveDate::from_ymd_opt(2024, 3, 12).unwrap(),
            selected: NaiveDate::from_ymd_opt(2024, 2, 29).unwrap(),
            state: State::Picking,
        };
        assert_eq!(view.shift(-12), NaiveDate::from_ymd_opt(2023, 2, 28));
        assert_eq!(view.shift(1), Some(view.today));
        view.selected = view.today;
        assert!(view.shift(1).is_none());
    }
}
