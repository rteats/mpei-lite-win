use mpei_core::schedule::*;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use time::{Date, Month, OffsetDateTime, format_description::well_known::Rfc3339};

fn date(y: i32, m: u8, d: u8) -> Date {
    Date::from_calendar_date(y, Month::try_from(m).unwrap(), d).unwrap()
}

fn week() -> WeekStart {
    WeekStart::containing(date(2026, 10, 5))
}

fn targets() -> Vec<Target> {
    parse_search(
        include_bytes!("fixtures/schedule-search.json"),
        TargetType::Group,
    )
    .unwrap()
}

fn sample_week(stamp: u64) -> ScheduleWeek {
    parse_week(
        include_bytes!("fixtures/schedule-week.json"),
        targets()[0].clone(),
        week(),
        stamp,
    )
    .unwrap()
}

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "mpei-schedule-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn android_ranking_codes_fuzzy_filters_and_deduplication() {
    let list = targets();
    assert_eq!(list[0].name, "А-17-24");
    assert_eq!(
        rank_targets(&list, "A1724", None, &[], &[], false)[0],
        list[0]
    );
    assert_eq!(
        rank_targets(&list, "B206", Some(TargetType::Room), &[], &[], false),
        [list[2].clone()]
    );
    assert_eq!(
        rank_targets(
            &list,
            "Семёновв",
            Some(TargetType::Lecturer),
            &[],
            &[],
            false
        ),
        [list[3].clone()]
    );
    assert_eq!(
        rank_targets(
            &[list[3].clone(), list[3].clone(), list[4].clone()],
            "семенов",
            None,
            &[],
            &[],
            false
        )
        .len(),
        2
    );
    assert_eq!(
        rank_targets(&list, "А-17-24", None, &[list[1].key()], &[], false)[0],
        list[0]
    );
    assert!(!should_query_server(" а ", None));
    assert!(should_query_server(" а ", Some(TargetType::Group)));
    assert!(should_query_server("А-17", None));
    assert!(!should_query_server("", Some(TargetType::Group)));
}

#[test]
fn schedule_wire_preserves_sunday_simultaneous_and_nonstandard_lessons() {
    let snapshot = sample_week(100);
    assert_eq!(snapshot.days.len(), 7);
    assert_eq!(snapshot.days[6].date, date(2026, 10, 11));
    assert_eq!(
        snapshot.days[6].lessons[0].groups,
        ["А-17-24", "Подгруппа 1"]
    );
    let monday = &snapshot.days[0].lessons;
    assert_eq!(monday.len(), 3);
    assert_eq!(monday[0].start, "09:05");
    assert_eq!(monday[1].name, "Алгебра");
    assert_eq!(monday[2].name, "Эксперимент");
    assert_eq!(lesson_period(&monday[0].start), None);
    assert_eq!(lesson_period(&monday[2].start), Some(7));
    assert_eq!(lesson_period("9:20"), Some(1));
    assert!(parse_week(b"[{}]", targets()[0].clone(), week(), 100).is_err());
}

#[test]
fn sunday_utc_rolls_into_moscow_monday_and_retention_is_inclusive() {
    let before = OffsetDateTime::parse("2026-10-04T20:59:59Z", &Rfc3339).unwrap();
    let after = OffsetDateTime::parse("2026-10-04T21:00:00Z", &Rfc3339).unwrap();
    assert_eq!(WeekStart::at_moscow(before).date(), date(2026, 9, 28));
    assert_eq!(WeekStart::at_moscow(after), week());
    assert!(week().retains(week().offset(-12).unwrap()));
    assert!(week().retains(week().offset(26).unwrap()));
    assert!(!week().retains(week().offset(-13).unwrap()));
    assert!(!week().retains(week().offset(27).unwrap()));
}

#[test]
fn week_cache_partitions_keys_restores_and_recovers() {
    let temp = Temp::new();
    let cache = ScheduleStore::new(temp.0.clone());
    let cached = sample_week(100);
    let key = WeekKey {
        target: cached.target.key(),
        week: week(),
    };
    assert!(cache.read_week(key).unwrap().is_none());
    cache.write_week(&cached).unwrap();
    assert_eq!(cache.read_week(key).unwrap(), Some(cached.clone()));
    let other = WeekKey {
        target: targets()[2].key(),
        ..key
    };
    assert!(cache.read_week(other).unwrap().is_none());
    let file = temp.0.join("weeks/group-101-2026-10-05.json");
    fs::write(&file, b"{ incomplete").unwrap();
    assert!(cache.read_week(key).unwrap().is_none());
    cache.write_week(&cached).unwrap();
    cache.write_week(&sample_week(200)).unwrap();
    assert_eq!(cache.read_week(key).unwrap().unwrap().fetched_at_ms, 200);
}

#[test]
fn favorites_recent_search_index_and_selection_round_trip() {
    let temp = Temp::new();
    let store = ScheduleStore::new(temp.0.clone());
    let list = targets();
    let mut profile = ScheduleProfile::default();
    profile.select(list[0].clone());
    profile.select(list[2].clone());
    profile.select(list[0].clone());
    profile.toggle_favorite(list[0].clone());
    profile.rename_favorite(list[0].key(), "  My Group  ");
    profile.remember_targets(&list);
    store.write_profile(&profile).unwrap();
    let profile = store.read_profile().unwrap();
    assert_eq!(profile.selected(), Some(&list[0]));
    assert_eq!(profile.recent(), &[list[0].clone(), list[2].clone()]);
    assert_eq!(profile.favorites()[0].name(), "My Group");
    assert_eq!(profile.local_search("B206", None), [list[2].clone()]);
}

#[test]
fn stale_queries_and_weeks_cannot_replace_current_results() {
    let list = targets();
    let w = sample_week(100);
    let mut state = ScheduleState::default();
    let a = state
        .begin_search("А17", None, &ScheduleProfile::default())
        .unwrap();
    let b = state
        .begin_search("B206", Some(TargetType::Room), &ScheduleProfile::default())
        .unwrap();
    assert!(!state.finish_search(a, Ok(vec![list[0].clone()]), &ScheduleProfile::default()));
    assert!(state.finish_search(b, Ok(vec![list[2].clone()]), &ScheduleProfile::default()));
    assert_eq!(state.search_results(), &[list[2].clone()]);
    let key = WeekKey {
        target: w.target.key(),
        week: week(),
    };
    let a = state.begin_week(key, Some(w.clone()), true).unwrap();
    assert_eq!(state.visible_week().unwrap().source, ScheduleSource::Cache);
    let b = state
        .begin_week(
            WeekKey {
                week: week().offset(1).unwrap(),
                ..key
            },
            None,
            true,
        )
        .unwrap();
    assert!(!state.finish_week(a, Ok(w.clone())));
    assert!(state.finish_week(b, Err(RemoteError::Unavailable)));
    assert!(state.week_error().is_some());
    let c = state.begin_week(key, Some(w.clone()), true).unwrap();
    assert!(state.finish_week(c, Err(RemoteError::Unavailable)));
    assert_eq!(state.visible_week().unwrap().week, w);
}

#[test]
fn http_uses_the_pinned_origin_and_encoded_query_contract() {
    let calls = search_urls("  А/1 & #  ", None).unwrap();
    assert_eq!(
        calls.iter().map(|(kind, _)| *kind).collect::<Vec<_>>(),
        TargetType::PRIMARY
    );
    for (kind, url) in calls {
        assert_eq!(url.origin().ascii_serialization(), "https://ts.mpei.ru");
        assert_eq!(url.path(), "/api/search");
        assert_eq!(
            url.query_pairs().collect::<Vec<_>>(),
            [
                ("term".into(), "А/1 & #".into()),
                ("type".into(), kind.api_name().into())
            ]
        );
        assert_eq!(url.fragment(), None);
    }
    assert!(search_urls("а", None).unwrap().is_empty());
    assert_eq!(search_urls("а", Some(TargetType::Person)).unwrap().len(), 1);
    let target = &targets()[2];
    let url = week_url(WeekKey {
        target: target.key(),
        week: week(),
    })
    .unwrap();
    assert_eq!(url.path(), "/api/schedule/auditorium/101");
    assert_eq!(
        url.query(),
        Some("start=2026.10.05&finish=2026.10.11&lng=1")
    );
}

#[test]
fn old_cache_and_repeated_query_completions_are_discarded() {
    let w = sample_week(100);
    let key = w.key();
    let mut state = ScheduleState::default();
    let original = state.begin_week(key, None, true).unwrap();
    let current = state.begin_week(key, None, true).unwrap();
    assert!(!state.apply_week_cache(original, w.clone()));
    assert!(state.apply_week_cache(current, w.clone()));
    assert!(state.finish_week(current, Ok(sample_week(200))));
    assert!(!state.apply_week_cache(current, w));
    assert_eq!(
        state.visible_week().unwrap().source,
        ScheduleSource::Network
    );
    let p = ScheduleProfile::default();
    let original = state.begin_search("А17", None, &p).unwrap();
    let current = state.begin_search("А17", None, &p).unwrap();
    assert!(!state.finish_search(original, Err(RemoteError::Unavailable), &p));
    assert!(state.finish_search(current, Ok(targets()), &p));
}

#[test]
fn asynchronous_historical_cache_hit_stops_the_network_plan() {
    let w = sample_week(100);
    let mut state = ScheduleState::default();
    let request = state.begin_week(w.key(), None, false).unwrap();
    assert!(state.apply_week_cache(request, w.clone()));
    assert!(!state.week_pending());
    assert_eq!(state.visible_week().unwrap().source, ScheduleSource::Cache);
    assert!(!state.finish_week(request, Ok(sample_week(200))));
    assert_eq!(state.visible_week().unwrap().week, w);
}

#[test]
fn prune_ignores_other_files_and_keeps_boundary_snapshots() {
    let dir = Temp::new();
    let store = ScheduleStore::new(dir.0.clone());
    let mut snapshot = sample_week(100);
    // Construct week responses through the same public wire parser.
    for offset in [-13, -12, 26, 27] {
        let w = week().offset(offset).unwrap();
        snapshot = parse_week(b"[]", snapshot.target.clone(), w, 100).unwrap();
        store.write_week(&snapshot).unwrap();
    }
    let unrelated = dir.0.join("weeks").join("notes-2026-01-05.json");
    fs::write(&unrelated, b"{}").unwrap();
    assert_eq!(store.prune_weeks(week()).unwrap(), 2);
    assert!(unrelated.exists());
    for (offset, retained) in [(-13, false), (-12, true), (26, true), (27, false)] {
        let key = WeekKey {
            target: snapshot.target.key(),
            week: week().offset(offset).unwrap(),
        };
        assert_eq!(store.read_week(key).unwrap().is_some(), retained);
    }
}

#[test]
fn invalid_or_oversized_cache_cannot_replace_the_last_good_snapshot() {
    let dir = Temp::new();
    let store = ScheduleStore::new(dir.0.clone());
    let initial = sample_week(100);
    store.write_week(&initial).unwrap();
    let mut invalid = initial.clone();
    invalid.days.pop();
    assert!(store.write_week(&invalid).is_err());
    let mut oversized = initial.clone();
    oversized.days[0].lessons[0].name = "x".repeat(4_000_001);
    assert!(store.write_week(&oversized).is_err());
    assert_eq!(store.read_week(initial.key()).unwrap(), Some(initial));
}

#[test]
fn custom_favorite_names_are_searchable_without_changing_target_identity() {
    let list = targets();
    let mut profile = ScheduleProfile::default();
    profile.remember_targets(&list);
    profile.toggle_favorite(list[0].clone());
    profile.rename_favorite(list[0].key(), "Моя любимая группа");

    assert_eq!(profile.local_search("  ЛЮБИМАЯ  ", None), [list[0].clone()]);
    assert!(
        profile
            .local_search("любимая", Some(TargetType::Room))
            .is_empty()
    );
    assert_eq!(profile.local_search("А-17-24", None)[0], list[0]);

    let mut state = ScheduleState::default();
    let request = state.begin_search("любимая", None, &profile).unwrap();
    assert!(state.finish_search(request, Ok(vec![list[0].clone()]), &profile));
    assert_eq!(state.search_results(), &[list[0].clone()]);
    profile.toggle_favorite(list[0].clone());
    assert!(profile.local_search("любимая", None).is_empty());
}

#[test]
fn discovery_growth_does_not_prevent_saving_essential_preferences() {
    let dir = Temp::new();
    let store = ScheduleStore::new(dir.0.clone());
    let list = targets();
    let mut profile = ScheduleProfile::default();
    profile.select(list[0].clone());
    profile.toggle_favorite(list[0].clone());
    profile.rename_favorite(list[0].key(), "Мой поток");
    let discovered: Vec<_> = (1_000..1_750)
        .map(|id| Target {
            id,
            name: format!("Synthetic target {id}"),
            description: "x".repeat(1_500),
            kind: TargetType::Group,
        })
        .collect();
    profile.remember_targets(&discovered);
    store.write_profile(&profile).unwrap();
    store.write_search_index(&profile).unwrap();
    let restored = store.read_profile().unwrap();
    assert_eq!(restored.selected(), Some(&list[0]));
    assert_eq!(restored.recent(), &[list[0].clone()]);
    assert_eq!(restored.favorites()[0].name(), "Мой поток");
}

#[test]
fn discovered_targets_survive_restart_and_cache_damage_does_not_hide_preferences() {
    let dir = Temp::new();
    let store = ScheduleStore::new(dir.0.clone());
    let list = targets();
    let mut profile = ScheduleProfile::default();
    profile.select(list[0].clone());
    profile.remember_targets(&[list[2].clone()]);
    store.write_profile(&profile).unwrap();
    store.write_search_index(&profile).unwrap();
    assert_eq!(
        store.read_profile().unwrap().local_search("В-206", None),
        [list[2].clone()]
    );

    let index = dir.0.join("search-index.json");
    fs::remove_file(&index).unwrap();
    fs::create_dir(&index).unwrap();
    assert!(store.write_search_index(&profile).is_err());
    profile.select(list[1].clone());
    store.write_profile(&profile).unwrap();
    let restored = store.read_profile().unwrap();
    assert_eq!(restored.selected(), Some(&list[1]));
    assert!(restored.local_search("В-206", None).is_empty());
}

#[test]
fn original_combined_profile_reads_without_losing_selected_target() {
    let dir = Temp::new();
    let store = ScheduleStore::new(dir.0.clone());
    let list = targets();
    let old = serde_json::json!({"version":1,"data":{
        "selected":&list[0], "favorites":[{"target":&list[0],"custom_name":"Мой поток"}],
        "recent":[&list[0]], "index":[&list[2]]
    }});
    fs::write(
        dir.0.join("profile.json"),
        serde_json::to_vec(&old).unwrap(),
    )
    .unwrap();
    let profile = store.read_profile().unwrap();
    assert_eq!(profile.selected(), Some(&list[0]));
    assert_eq!(profile.favorites()[0].name(), "Мой поток");
    assert_eq!(profile.local_search("В-206", None), [list[2].clone()]);
    store.write_search_index(&profile).unwrap();
    store.write_profile(&profile).unwrap();
    assert_eq!(store.read_profile().unwrap(), profile);
}

#[test]
fn former_week_snapshot_date_strings_are_still_compatible() {
    let week = sample_week(42);
    let mut json = serde_json::to_value(&week).unwrap();
    assert_eq!(json["week"], "2026-10-05");
    assert_eq!(json["days"][6]["date"], "2026-10-11");
    assert_eq!(
        serde_json::from_value::<ScheduleWeek>(json.clone()).unwrap(),
        week
    );
    json["week"] = serde_json::json!("2026-10-06");
    assert!(serde_json::from_value::<ScheduleWeek>(json).is_err());
}
