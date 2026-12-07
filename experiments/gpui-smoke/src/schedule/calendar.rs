use time::{Date, Duration};

const YEARS: std::ops::RangeInclusive<i32> = 2000..=2100;
const MONTHS: [&str; 12] = [
    "Январь",
    "Февраль",
    "Март",
    "Апрель",
    "Май",
    "Июнь",
    "Июль",
    "Август",
    "Сентябрь",
    "Октябрь",
    "Ноябрь",
    "Декабрь",
];

#[derive(Clone, Copy)]
pub struct Calendar {
    pub selected: Date,
}

impl Calendar {
    pub fn from_week(date: Date) -> Self {
        let minimum =
            Date::from_calendar_date(2000, time::Month::January, 1).expect("minimum calendar date");
        Self {
            selected: date.max(minimum),
        }
    }

    pub fn title(self) -> String {
        format!(
            "{} {}",
            MONTHS[usize::from(u8::from(self.selected.month()) - 1)],
            self.selected.year()
        )
    }

    pub fn first(self) -> Date {
        self.selected.replace_day(1).expect("first of month")
    }

    pub fn last(self) -> Date {
        self.selected
            .replace_day(self.selected.month().length(self.selected.year()))
            .expect("last of month")
    }

    pub fn cells(self) -> impl Iterator<Item = [Option<Date>; 7]> {
        let first = self.first();
        let start = i64::from(first.weekday().number_days_from_monday());
        (0..6).map(move |row| {
            std::array::from_fn(|column| {
                let date = first + Duration::days(row * 7 + column as i64 - start);
                (date.month() == first.month()).then_some(date)
            })
        })
    }

    pub fn step_days(&mut self, days: i64) {
        if let Some(date) = self.selected.checked_add(Duration::days(days))
            && YEARS.contains(&date.year())
        {
            self.selected = date;
        }
    }

    pub fn step_month(&mut self, next: bool) {
        let month = self.selected.month();
        let destination = if next {
            self.last().next_day()
        } else {
            self.first().previous_day()
        };
        if let Some(date) = destination
            && YEARS.contains(&date.year())
        {
            debug_assert_ne!(date.month(), month);
            let day = self.selected.day().min(date.month().length(date.year()));
            self.selected = date.replace_day(day).expect("clamped month day");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::Month;

    #[test]
    fn month_movement_clamps_and_arrow_crosses_real_boundary() {
        let mut calendar = Calendar {
            selected: Date::from_calendar_date(2028, Month::January, 31).unwrap(),
        };
        calendar.step_month(true);
        assert_eq!(calendar.selected.to_string(), "2028-02-29");
        assert_eq!(calendar.cells().flatten().flatten().count(), 29);
        calendar.step_days(1);
        assert_eq!(calendar.selected.to_string(), "2028-03-01");
    }
}
