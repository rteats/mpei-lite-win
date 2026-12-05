use mpei_core::bars::{AcademicSnapshot, GradeChangeTracker, grade_changes_caption};
use serde_json::json;

fn snapshot(
    student: &str,
    semester: &str,
    activities: &[(&str, &str, Option<&str>)],
) -> AcademicSnapshot {
    serde_json::from_value(json!({
        "student": student,
        "fetched_at_ms": 42,
        "name": "Синтетический студент",
        "group": "А-12",
        "semester": semester,
        "profile": [],
        "disciplines": [{
            "name": "Физика",
            "instructor": "",
            "assessment": "",
            "activities": activities.iter().map(|(name, week, mark)| json!({
                "kind": "Assessment", "name": name, "week": week, "mark_and_date": mark
            })).collect::<Vec<_>>(),
        }],
        "summary": {
            "grades": [], "attendance": [], "notes": [],
        }
    }))
    .unwrap()
}

const FALL: &str = "Осенний 2026";

#[test]
fn first_sync_sets_baseline_then_new_and_corrected_grades_are_detected() {
    let old = snapshot(
        "first",
        FALL,
        &[("КМ 1", "3", Some("3 (01.10)")), ("КМ 2", "3", None)],
    );
    let fresh = snapshot(
        "first",
        FALL,
        &[("КМ 1", "3", Some("4 (10.10)")), ("КМ 2", "3", Some("5"))],
    );
    let mut state = GradeChangeTracker::default();
    state.observe(None, &old);
    assert!(state.pending().is_empty());
    state.observe(Some(&old), &fresh);
    assert_eq!(
        grade_changes_caption(state.pending()),
        "Новых: 1 · исправлено: 1"
    );
    assert_eq!(state.pending()[0].before.as_deref(), Some("3"));
    assert_eq!(state.pending()[0].after, "4");
    assert_eq!(state.pending()[1].before, None);
    assert_eq!(state.pending()[1].after, "5");
}

#[test]
fn date_only_edits_and_reordering_including_duplicate_keys_are_ignored() {
    let old = snapshot(
        "first",
        FALL,
        &[
            ("КМ 1", "3", Some("4")),
            ("КМ 2", "4", Some("5 (01.10)")),
            ("КМ 1", "3", Some("3")),
        ],
    );
    let fresh = snapshot(
        "first",
        FALL,
        &[
            ("КМ 2", "4", Some("5,0 (10.10)")),
            ("КМ 1", "3", Some("3")),
            ("КМ 1", "3", Some("4")),
        ],
    );
    let mut state = GradeChangeTracker::default();
    state.observe(None, &old);
    state.observe(Some(&old), &fresh);
    assert!(state.pending().is_empty());
}

#[test]
fn textual_marks_ignore_dates_and_placeholders_are_not_grades() {
    let old = snapshot(
        "first",
        FALL,
        &[
            ("КМ 1", "3", Some("Зачтено (01.10.2026)")),
            ("КМ 2", "3", Some("—")),
            ("КМ 3", "4", Some("Незачёт / 02.03")),
        ],
    );
    let fresh = snapshot(
        "first",
        FALL,
        &[
            ("КМ 1", "3", Some("Зачтено (10.10.2026)")),
            ("КМ 2", "3", Some("2")),
            ("КМ 3", "4", Some("Незачёт 03.03")),
        ],
    );
    let mut state = GradeChangeTracker::default();
    state.observe(None, &old);
    state.observe(Some(&old), &fresh);
    assert_eq!(state.pending().len(), 1);
    assert_eq!(state.pending()[0].activity_name, "КМ 2");
    assert!(state.pending()[0].is_new());
}

#[test]
fn newly_added_graded_activity_is_an_unacknowledged_change() {
    let old = snapshot("first", FALL, &[("КМ 1", "3", Some("4"))]);
    let fresh = snapshot(
        "first",
        FALL,
        &[("КМ 1", "3", Some("4")), ("КМ 2", "4", Some("5"))],
    );
    let mut state = GradeChangeTracker::default();
    state.observe(None, &old);
    state.observe(Some(&old), &fresh);
    assert_eq!(state.pending()[0].activity_name, "КМ 2");
    assert_eq!(grade_changes_caption(state.pending()), "Новая оценка");
}

#[test]
fn identity_or_semester_change_does_not_compare_or_carry_the_previous_pending_marks() {
    let old = snapshot("first", FALL, &[("КМ 1", "3", None)]);
    let fresh = snapshot("first", FALL, &[("КМ 1", "3", Some("4"))]);
    let mut state = GradeChangeTracker::default();
    state.observe(None, &old);
    state.observe(Some(&old), &fresh);
    assert_eq!(state.pending().len(), 1);
    let mut other_student = state.clone();
    other_student.observe(
        Some(&fresh),
        &snapshot("second", FALL, &[("КМ 1", "3", Some("5"))]),
    );
    assert!(other_student.pending().is_empty());
    state.observe(
        Some(&fresh),
        &snapshot("first", "Весенний 2027", &[("КМ 1", "3", Some("5"))]),
    );
    assert!(state.pending().is_empty());
}

#[test]
fn ack_from_an_older_view_does_not_remove_a_newer_correction() {
    let old = snapshot("first", FALL, &[("КМ 1", "3", None)]);
    let fresh = snapshot("first", FALL, &[("КМ 1", "3", Some("2"))]);
    let corrected = snapshot("first", FALL, &[("КМ 1", "3", Some("4"))]);
    let mut state = GradeChangeTracker::default();
    state.observe(None, &old);
    state.observe(Some(&old), &fresh);
    let reviewed = state.pending().to_vec();
    state.observe(Some(&fresh), &corrected);
    assert!(state.acknowledge(&reviewed));
    assert_eq!(state.pending().len(), 1);
    assert_eq!(state.pending()[0].before.as_deref(), Some("2"));
    assert_eq!(state.pending()[0].after, "4");
}
