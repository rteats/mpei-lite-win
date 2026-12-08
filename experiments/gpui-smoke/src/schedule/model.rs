use mpei_core::schedule::{
    Lesson, MoscowScheduleTime, ScheduleWeek, Target, TimetableDirection, WeekStart,
    next_timetable_slot, parse_week, timetable_rows,
};
use time::{Date, OffsetDateTime};

pub const FIXTURE: &[u8] = include_bytes!("../../fixtures/weekly-schedule.json");
pub type Slot = (usize, usize);

pub struct Row {
    pub start: String,
    pub period: Option<u8>,
    pub cells: [Vec<Lesson>; 7],
}

pub struct Week {
    pub snapshot: ScheduleWeek,
    pub rows: Vec<Row>,
}

impl Week {
    fn from_snapshot(snapshot: ScheduleWeek) -> Self {
        let rows = timetable_rows(&snapshot)
            .into_iter()
            .map(|row| Row {
                start: row.start.unwrap_or_else(|| "—".into()),
                period: row.period,
                cells: row.lessons.map(|cell| cell.into_iter().cloned().collect()),
            })
            .collect();
        Self { snapshot, rows }
    }
}

pub struct FixtureSchedule {
    pub clock: MoscowScheduleTime,
    pub weeks: [Week; 3],
    current: usize,
    empty: Option<Week>,
    public: bool,
    today: WeekStart,
    pub selected: Option<Slot>,
    pub detail: Detail,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Detail {
    Closed,
    List(usize),
    Lesson(usize),
}

impl FixtureSchedule {
    /// Build immutable synthetic weeks and rows before starting the event loop.
    #[cfg(test)]
    pub fn load() -> Self {
        Self::for_target(super::search::targets()[0].clone(), FIXTURE)
    }

    pub fn for_target(target: Target, data: &[u8]) -> Self {
        // Sunday 22:30 UTC is Monday 01:30 in Moscow.
        let instant =
            OffsetDateTime::from_unix_timestamp(1_791_153_000).expect("fixed fixture instant");
        let today = WeekStart::at_moscow(instant);
        let weeks = [-1, 0, 1].map(|offset| {
            let monday = today.offset(offset).expect("fixture week");
            let snapshot = parse_week(data, target.clone(), monday, 0).expect("synthetic week");
            Week::from_snapshot(snapshot)
        });
        Self {
            clock: MoscowScheduleTime::from_instant(instant),
            weeks,
            current: 1,
            empty: None,
            public: false,
            today,
            selected: None,
            detail: Detail::Closed,
        }
    }

    pub fn public(instant: OffsetDateTime) -> Self {
        let today = WeekStart::at_moscow(instant);
        let target = Target {
            id: 0,
            kind: mpei_core::schedule::TargetType::Group,
            name: "Выберите группу".into(),
            description: String::new(),
        };
        Self {
            clock: MoscowScheduleTime::from_instant(instant),
            weeks: std::array::from_fn(|_| Self::blank(&target, today)),
            current: 1,
            empty: None,
            public: true,
            today,
            selected: None,
            detail: Detail::Closed,
        }
    }

    fn blank(target: &Target, week: WeekStart) -> Week {
        Week::from_snapshot(ScheduleWeek {
            target: target.clone(),
            week,
            days: Vec::new(),
            fetched_at_ms: 0,
        })
    }

    pub fn today(&self) -> WeekStart {
        self.today
    }

    pub fn select_public(&mut self, target: Target, week: WeekStart) {
        if self.week().snapshot.target.key() != target.key() || self.week().snapshot.week != week {
            self.weeks[self.current] = Self::blank(&target, week);
            self.selected = None;
            self.detail = Detail::Closed;
        }
    }

    pub fn week(&self) -> &Week {
        self.empty.as_ref().unwrap_or(&self.weeks[self.current])
    }

    pub fn show_public_today(&mut self, now: OffsetDateTime) {
        let target = self.week().snapshot.target.clone();
        self.select_public(target, WeekStart::at_moscow(now));
    }

    pub fn show_week(&mut self, index: usize) {
        if self.public {
            self.select_public(self.week().snapshot.target.clone(), self.today);
            return;
        }
        if index < self.weeks.len() && (index != self.current || self.empty.is_some()) {
            self.empty = None;
            self.current = index;
            self.selected = None;
            self.detail = Detail::Closed;
        }
    }

    pub fn show_date(&mut self, date: Date) {
        let Some(week) =
            WeekStart::from_calendar_date(date.year(), date.month().into(), date.day())
        else {
            return;
        };
        if self.public {
            self.select_public(self.week().snapshot.target.clone(), week);
            return;
        }
        if let Some(index) = self
            .weeks
            .iter()
            .position(|fixture| fixture.snapshot.week == week)
        {
            self.show_week(index);
        } else if week != self.week().snapshot.week {
            let target = self.week().snapshot.target.clone();
            self.empty = Some(Self::blank(&target, week));
            self.selected = None;
            self.detail = Detail::Closed;
        }
    }

    fn padded_week(&self, delta: isize) -> Option<WeekStart> {
        let week = self
            .week()
            .snapshot
            .week
            .offset(i32::try_from(delta).ok()?)?;
        (week.sunday().year() >= 2000 && week.date().year() <= 2100).then_some(week)
    }

    pub fn can_step_week(&self, delta: isize) -> bool {
        if self.public || self.empty.is_some() {
            self.padded_week(delta).is_some()
        } else {
            self.current
                .checked_add_signed(delta)
                .is_some_and(|index| index < self.weeks.len())
        }
    }

    pub fn step_week(&mut self, delta: isize) {
        if self.public || self.empty.is_some() {
            if let Some(week) = self.padded_week(delta) {
                let date = if week.date().year() < 2000 {
                    week.sunday()
                } else {
                    week.date()
                };
                self.show_date(date);
            }
        } else if let Some(index) = self.current.checked_add_signed(delta) {
            self.show_week(index);
        }
    }

    pub fn outside_fixtures(&self) -> bool {
        !self.public && self.empty.is_some()
    }

    pub fn replace_current(&mut self, snapshot: ScheduleWeek) {
        if self.empty.is_some() || snapshot.key() != self.week().snapshot.key() {
            return;
        }
        let current = &mut self.weeks[self.current];
        if snapshot.days == current.snapshot.days {
            // A new fetch timestamp doesn't change row or lesson indices.
            current.snapshot = snapshot;
        } else {
            let updated = Week::from_snapshot(snapshot);
            self.selected = self.selected.and_then(|(row, day)| {
                let previous = current.rows.get(row)?;
                let lessons = previous.cells.get(day)?;
                let row = updated
                    .rows
                    .iter()
                    .position(|row| row.start == previous.start && &row.cells[day] == lessons)?;
                Some((row, day))
            });
            if self.selected.is_none() {
                self.detail = Detail::Closed;
            }
            *current = updated;
        }
    }

    pub fn lessons(&self, (row, day): Slot) -> &[Lesson] {
        &self.week().rows[row].cells[day]
    }

    pub fn open_slot(&mut self, slot: Slot) {
        self.detail = match self.lessons(slot).len() {
            0 => return,
            1 => Detail::Lesson(0),
            _ => Detail::List(0),
        };
        self.selected = Some(slot);
    }

    pub fn move_slot(&mut self, direction: TimetableDirection) {
        let occupied = self
            .week()
            .rows
            .iter()
            .enumerate()
            .flat_map(|(row, cells)| {
                cells
                    .cells
                    .iter()
                    .enumerate()
                    .filter(|(_, lessons)| !lessons.is_empty())
                    .map(move |(day, _)| (row, day))
            });
        self.selected = match self.selected {
            Some(slot) => next_timetable_slot(slot, direction, occupied),
            None => occupied.into_iter().next(),
        };
        self.detail = Detail::Closed;
    }

    pub fn move_group_selection(&mut self, step: isize) {
        if let (Detail::List(index), Some(slot)) = (self.detail, self.selected) {
            let count = self.lessons(slot).len();
            if let Some(next) = index.checked_add_signed(step).filter(|&next| next < count) {
                self.detail = Detail::List(next);
            }
        }
    }

    pub fn open_selection(&mut self) {
        if let Detail::List(index) = self.detail {
            self.detail = Detail::Lesson(index);
        } else if let Some(slot) = self.selected {
            self.open_slot(slot);
        }
    }

    pub fn close_detail(&mut self) {
        self.detail = match (self.detail, self.selected) {
            (Detail::Lesson(index), Some(slot)) if self.lessons(slot).len() > 1 => {
                Detail::List(index)
            }
            _ => Detail::Closed,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_timetable_starts_empty_and_never_uses_an_old_group_or_week() {
        let now = OffsetDateTime::from_unix_timestamp(1_791_153_000).unwrap();
        let mut model = FixtureSchedule::public(now);
        assert_eq!(model.week().snapshot.week.date().to_string(), "2026-10-05");
        assert!(model.week().snapshot.days.is_empty());
        let [first, _, _, second] = super::super::search::targets();
        let monday = model.week().snapshot.week;
        model.select_public(first.clone(), monday);
        let old = parse_week(FIXTURE, first, monday, 1).unwrap();
        model.replace_current(old.clone());
        assert_eq!(model.lessons((0, 0))[0].name, "Вне сетки");
        model.step_week(1);
        model.replace_current(old.clone());
        assert!(model.week().snapshot.days.is_empty());
        assert_eq!(model.week().snapshot.week.date().to_string(), "2026-10-12");
        model.select_public(second.clone(), monday);
        model.replace_current(old);
        assert_eq!(model.week().snapshot.target, second);
        assert!(model.week().snapshot.days.is_empty());
        assert!(!model.outside_fixtures());
    }

    #[test]
    fn unchanged_refresh_updates_freshness_without_closing_the_lesson() {
        let now = OffsetDateTime::from_unix_timestamp(1_791_153_000).unwrap();
        let mut model = FixtureSchedule::public(now);
        let [target, _, _, _] = super::super::search::targets();
        let monday = model.week().snapshot.week;
        model.select_public(target.clone(), monday);
        model.replace_current(parse_week(FIXTURE, target.clone(), monday, 1).unwrap());
        model.open_slot((0, 0));

        model.replace_current(parse_week(FIXTURE, target, monday, 2).unwrap());
        assert_eq!(model.week().snapshot.fetched_at_ms, 2);
        assert_eq!(model.selected, Some((0, 0)));
        assert!(model.detail == Detail::Lesson(0));

        let mut changed = model.week().snapshot.clone();
        let lesson = &mut changed.days[0].lessons[0];
        lesson.name = "Другое занятие".into();
        model.replace_current(changed);
        assert_eq!(model.lessons((0, 0))[0].name, "Другое занятие");
        assert_eq!(model.selected, None);
        assert!(model.detail == Detail::Closed);
    }

    #[test]
    fn refresh_remaps_an_unchanged_open_slot_after_an_earlier_row_is_inserted() {
        let now = OffsetDateTime::from_unix_timestamp(1_791_153_000).unwrap();
        let mut model = FixtureSchedule::public(now);
        let [target, _, _, _] = super::super::search::targets();
        let monday = model.week().snapshot.week;
        model.select_public(target.clone(), monday);
        model.replace_current(parse_week(FIXTURE, target, monday, 1).unwrap());
        model.open_slot((0, 0));
        assert_eq!(model.lessons((0, 0))[0].name, "Вне сетки");

        let mut changed = model.week().snapshot.clone();
        let mut added = changed.days[0].lessons[0].clone();
        added.start = "07:15".into();
        added.end = "08:00".into();
        added.name = "Новая консультация".into();
        changed.days[0].lessons.push(added);
        changed.fetched_at_ms = 2;
        model.replace_current(changed);

        assert_eq!(model.lessons((0, 0))[0].name, "Новая консультация");
        let selected = model.selected.expect("the unchanged slot remains selected");
        assert_eq!(selected, (1, 0));
        assert_eq!(model.lessons(selected)[0].name, "Вне сетки");
        assert!(model.detail == Detail::Lesson(0));

        let mut removed = model.week().snapshot.clone();
        removed.days[0]
            .lessons
            .retain(|lesson| lesson.name != "Вне сетки");
        model.replace_current(removed);
        assert_eq!(model.selected, None);
        assert!(model.detail == Detail::Closed);
    }

    #[test]
    fn today_keeps_the_target_and_uses_moscow_midnight_when_invoked() {
        let sunday = Date::from_calendar_date(2026, time::Month::October, 11)
            .unwrap()
            .with_hms(20, 59, 59)
            .unwrap()
            .assume_utc();
        let monday_moscow = sunday + time::Duration::seconds(1);
        let mut model = FixtureSchedule::public(sunday);
        let [target, _, _, _] = super::super::search::targets();
        let week = model.week().snapshot.week;
        model.select_public(target.clone(), week);
        model.replace_current(parse_week(FIXTURE, target.clone(), week, 1).unwrap());
        model.open_slot((0, 0));

        model.show_public_today(sunday);
        assert_eq!(model.week().snapshot.week, week);
        assert_eq!(model.selected, Some((0, 0)));

        model.show_public_today(monday_moscow);
        assert_eq!(monday_moscow.date(), sunday.date());
        assert_eq!(model.week().snapshot.week, week.offset(1).unwrap());
        assert_eq!(model.week().snapshot.target, target);
        assert!(model.week().snapshot.days.is_empty());
        assert_eq!(model.selected, None);
    }

    #[test]
    fn fixed_clock_selects_moscow_monday_not_utc_sunday() {
        let model = FixtureSchedule::load();
        assert_eq!(model.week().snapshot.week.date().to_string(), "2026-10-05");
        assert_eq!(model.clock.day_in(model.week().snapshot.week), Some(0));
    }

    #[test]
    fn actual_time_and_multiple_lessons_survive_the_grid_projection() {
        let mut model = FixtureSchedule::load();
        assert_eq!(model.week().rows[0].start, "09:05");
        assert_eq!(model.week().rows[0].period, None);
        assert_eq!(model.lessons((0, 0))[0].name, "Вне сетки");
        assert_eq!(model.lessons((1, 6))[0].name, "Практикум");
        assert_eq!(model.week().rows[7].period, Some(7));
        assert_eq!(model.lessons((7, 0))[0].name, "Алгебра");
        assert_eq!(model.lessons((7, 0))[1].name, "Эксперимент");

        model.open_slot((7, 0));
        assert!(model.detail == Detail::List(0));
        model.move_group_selection(1);
        model.open_selection();
        assert!(model.detail == Detail::Lesson(1));
        model.close_detail();
        assert!(model.detail == Detail::List(1));
        assert_eq!(model.selected, Some((7, 0)));
        model.open_selection();
        assert!(model.detail == Detail::Lesson(1));
    }

    #[test]
    fn chosen_calendar_date_keeps_target_and_only_clears_a_different_week() {
        let mut model = FixtureSchedule::load();
        let target = model.week().snapshot.target.key();
        model.open_slot((0, 0));
        model.show_date(Date::from_calendar_date(2026, time::Month::October, 7).unwrap());
        assert_eq!(model.selected, Some((0, 0)));
        model.show_date(Date::from_calendar_date(2026, time::Month::September, 30).unwrap());
        assert_eq!(model.week().snapshot.week.date().to_string(), "2026-09-28");
        assert_eq!(model.selected, None);
        model.show_date(Date::from_calendar_date(2026, time::Month::November, 28).unwrap());
        assert_eq!(model.week().snapshot.week.date().to_string(), "2026-11-23");
        assert_eq!(model.week().snapshot.target.key(), target);
        assert!(model.outside_fixtures());
        assert!(model.week().snapshot.days.is_empty());
        model.show_week(1);
        assert!(!model.outside_fixtures());
        assert_eq!(model.week().snapshot.week.date().to_string(), "2026-10-05");
    }

    #[test]
    fn changing_weeks_clears_the_old_slot_and_today_returns_to_fixed_week() {
        let mut model = FixtureSchedule::load();
        model.open_slot((0, 0));
        model.step_week(1);
        assert_eq!(model.week().snapshot.week.date().to_string(), "2026-10-12");
        assert_eq!(model.selected, None);
        assert_eq!(model.lessons((1, 0))[0].name, "Моделирование");
        model.step_week(1);
        assert_eq!(model.current, 2);
        model.show_week(1);
        assert_eq!(model.week().snapshot.week.date().to_string(), "2026-10-05");
        model.step_week(-1);
        assert_eq!(model.lessons((0, 0))[0].name, "Вводное занятие");
    }
}
