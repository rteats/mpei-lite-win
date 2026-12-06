use mpei_core::schedule::{
    Lesson, MoscowScheduleTime, ScheduleWeek, Target, TargetType, TimetableDirection, WeekStart,
    next_timetable_slot, parse_week, timetable_rows,
};
use time::OffsetDateTime;

const FIXTURE: &[u8] = include_bytes!("../../fixtures/weekly-schedule.json");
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

pub struct FixtureSchedule {
    pub clock: MoscowScheduleTime,
    pub weeks: [Week; 3],
    pub current: usize,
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
    pub fn load() -> Self {
        // Sunday 22:30 UTC is Monday 01:30 in Moscow.
        let instant =
            OffsetDateTime::from_unix_timestamp(1_791_153_000).expect("fixed fixture instant");
        let today = WeekStart::at_moscow(instant);
        let target = Target {
            id: 1,
            name: "ТЕСТ-01".into(),
            description: String::new(),
            kind: TargetType::Group,
        };
        let weeks = [-1, 0, 1].map(|offset| {
            let monday = today.offset(offset).expect("fixture week");
            let snapshot = parse_week(FIXTURE, target.clone(), monday, 0).expect("synthetic week");
            let rows = timetable_rows(&snapshot)
                .into_iter()
                .map(|row| Row {
                    start: row.start.unwrap_or_else(|| "—".into()),
                    period: row.period,
                    cells: row.lessons.map(|cell| cell.into_iter().cloned().collect()),
                })
                .collect();
            Week { snapshot, rows }
        });
        Self {
            clock: MoscowScheduleTime::from_instant(instant),
            weeks,
            current: 1,
            selected: None,
            detail: Detail::Closed,
        }
    }

    pub fn week(&self) -> &Week {
        &self.weeks[self.current]
    }

    pub fn show_week(&mut self, index: usize) {
        if index < self.weeks.len() && index != self.current {
            self.current = index;
            self.selected = None;
            self.detail = Detail::Closed;
        }
    }

    pub fn step_week(&mut self, delta: isize) {
        if let Some(index) = self.current.checked_add_signed(delta) {
            self.show_week(index);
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
