//! Plain-text representation matching the accepted timetable copy format.
use mpei_core::schedule::Lesson;
use std::fmt::Write;
use time::Date;

pub fn slot_text(date: Date, lessons: &[Lesson]) -> Option<String> {
    if lessons.is_empty() {
        return None;
    }
    let text = lessons
        .iter()
        .map(|lesson| {
            let time = format!("{}–{} (МСК)", lesson.start, lesson.end);
            let groups = lesson.groups.join(", ");
            let mut text = format!("{}\r\n\r\n{date}\r\nВремя: {time}", lesson.name);
            for (label, value) in [
                ("Тип", lesson.kind.as_str()),
                ("Преподаватель", &lesson.lecturer),
                ("Аудитория", &lesson.room),
                ("Группы", &groups),
            ] {
                if !value.trim().is_empty() {
                    write!(text, "\r\n{label}: {value}").expect("write to string");
                }
            }
            text
        })
        .collect::<Vec<_>>()
        .join("\r\n\r\n──────────\r\n\r\n");
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_slot_has_no_payload_and_missing_optional_fields_are_omitted() {
        let day = Date::from_calendar_date(2026, time::Month::October, 5).unwrap();
        assert!(slot_text(day, &[]).is_none());
        let lesson = Lesson {
            name: "Занятие".into(),
            start: "09:05".into(),
            end: "10:10".into(),
            room: "Т-102".into(),
            kind: String::new(),
            lecturer: String::new(),
            groups: Vec::new(),
        };
        assert_eq!(
            slot_text(day, &[lesson]).as_deref(),
            Some("Занятие\r\n\r\n2026-10-05\r\nВремя: 09:05–10:10 (МСК)\r\nАудитория: Т-102")
        );
    }
}
