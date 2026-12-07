use super::model::{FIXTURE, FixtureSchedule};
use mpei_core::schedule::{
    RemoteError, ScheduleProfile, ScheduleState, SearchRequest, Target, TargetKey, TargetType,
};
use std::collections::HashMap;
use std::time::Duration;

const LECTURER: &[u8] = include_bytes!("../../fixtures/lecturer-schedule.json");
const ROOM: &[u8] = include_bytes!("../../fixtures/room-schedule.json");
const OTHER_GROUP: &[u8] = include_bytes!("../../fixtures/other-group-schedule.json");

pub fn targets() -> [Target; 4] {
    [
        (1, "ТЕСТ-01", "Основная учебная группа", TargetType::Group),
        (
            1,
            "Учебный преподаватель 2",
            "Синтетический преподаватель",
            TargetType::Lecturer,
        ),
        (1, "Т-206", "Синтетическая аудитория", TargetType::Room),
        (
            2,
            "ТЕСТ-02",
            "Дополнительная учебная группа",
            TargetType::Group,
        ),
    ]
    .map(|(id, name, description, kind)| Target {
        id,
        name: name.into(),
        description: description.into(),
        kind,
    })
}

pub fn timetables() -> HashMap<TargetKey, FixtureSchedule> {
    targets()
        .into_iter()
        .zip([FIXTURE, LECTURER, ROOM, OTHER_GROUP])
        .map(|(target, fixture)| (target.key(), FixtureSchedule::for_target(target, fixture)))
        .collect()
}

#[derive(Default)]
pub struct Search {
    pub state: ScheduleState,
    pub profile: ScheduleProfile,
    pub query: String,
    pub kind: Option<TargetType>,
    pub highlighted: Option<TargetKey>,
    pub offline: bool,
}

impl Search {
    #[cfg(test)]
    pub fn new() -> Self {
        Self::with_profile(ScheduleProfile::default())
    }

    pub fn with_profile(saved: ScheduleProfile) -> Self {
        let known = targets();
        let mut profile = ScheduleProfile::default();
        profile.remember_targets(&known[..3]);
        // Never surface or rewrite unknown stored records, even if they use a
        // fixture ID. Recover only canonical fixture targets and display names.
        for favorite in saved
            .favorites()
            .iter()
            .filter(|f| known.contains(&f.target))
        {
            profile.toggle_favorite(favorite.target.clone());
            profile.rename_favorite(favorite.target.key(), favorite.name());
        }
        if let Some(selected) = saved.selected().filter(|t| known.contains(t)) {
            for target in saved.recent().iter().rev().filter(|t| known.contains(t)) {
                profile.select(target.clone());
            }
            profile.select(selected.clone());
        }
        let discovered: Vec<_> = known
            .iter()
            .filter(|t| saved.local_search(&t.name, Some(t.kind)).contains(t))
            .cloned()
            .collect();
        profile.remember_targets(&discovered);
        let mut search = Self {
            profile,
            ..Self::default()
        };
        search.sync_highlight();
        search
    }

    pub fn favorites(&self) -> Vec<&mpei_core::schedule::Favorite> {
        self.profile.matching_favorites(&self.query, self.kind)
    }

    pub fn recent(&self) -> impl Iterator<Item = &Target> {
        self.profile.recent().iter().filter(|target| {
            self.query.trim().is_empty() && self.kind.is_none_or(|kind| target.kind == kind)
        })
    }

    fn choices(&self) -> Vec<&Target> {
        let mut seen = std::collections::HashSet::new();
        self.state
            .search_results()
            .iter()
            .chain(
                self.favorites()
                    .into_iter()
                    .map(|favorite| &favorite.target),
            )
            .chain(self.recent())
            .filter(|target| seen.insert(target.key()))
            .collect()
    }

    pub fn begin(&mut self) -> Option<SearchRequest> {
        self.offline = false;
        let request = self
            .state
            .begin_search(&self.query, self.kind, &self.profile);
        self.sync_highlight();
        request
    }

    pub fn finish(
        &mut self,
        request: SearchRequest,
        result: Result<Vec<Target>, RemoteError>,
    ) -> bool {
        let failed = result.is_err();
        let found = result.as_ref().ok().cloned();
        if !self.state.finish_search(request, result, &self.profile) {
            return false;
        }
        if let Some(found) = found {
            self.profile.remember_targets(&found);
        }
        self.offline = failed;
        self.sync_highlight();
        true
    }

    pub fn sync_highlight(&mut self) {
        let results = self.choices();
        if !results
            .iter()
            .any(|target| Some(target.key()) == self.highlighted)
        {
            self.highlighted = results.first().map(|target| target.key());
        }
    }

    pub fn move_highlight(&mut self, step: isize) {
        let list = self.choices();
        if let Some(index) = list
            .iter()
            .position(|target| Some(target.key()) == self.highlighted)
            && let Some(target) = index
                .checked_add_signed(step)
                .and_then(|next| list.get(next))
        {
            self.highlighted = Some(target.key());
        }
    }

    pub fn selected_result(&self) -> Option<Target> {
        self.choices()
            .into_iter()
            .find(|target| Some(target.key()) == self.highlighted)
            .cloned()
    }
}

// Deterministic transport stand-in. Slow unfiltered searches and fast filtered
// searches let the GUI harness prove a real out-of-order callback. The lecturer
// category deliberately fails: both cached results and no-results can be tested.
pub fn delay(request: &SearchRequest) -> Duration {
    Duration::from_millis(match request.kind {
        None => 950,
        _ => 75,
    })
}

pub fn respond(request: &SearchRequest) -> Result<Vec<Target>, RemoteError> {
    if request.kind == Some(TargetType::Lecturer) {
        return Err(RemoteError::Unavailable);
    }
    // The core ranking is shared even in the transport fixture; no separate
    // matching rules, live I/O, or real addresses.
    Ok(mpei_core::schedule::rank_targets(
        &targets(),
        &request.query,
        request.kind,
        &[],
        &[],
        false,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mixed_code_is_local_then_ranked_and_filter_rejects_late_completion() {
        let mut s = Search::new();
        s.query = "ТECТ-01".into();
        let old = s.begin().unwrap();
        assert_eq!(s.selected_result().unwrap().name, "ТЕСТ-01");
        s.kind = Some(TargetType::Room);
        s.query = "T-206".into();
        let new = s.begin().unwrap();
        assert_eq!(s.selected_result().unwrap().kind, TargetType::Room);
        assert!(s.finish(new.clone(), respond(&new)));
        assert!(!s.finish(old.clone(), respond(&old)));
        assert_eq!(s.state.search_results().len(), 1);
        assert_eq!(s.selected_result().unwrap().name, "Т-206");
    }

    #[test]
    fn typed_target_keys_and_own_weeks_do_not_leak_lessons() {
        let weeks = timetables();
        let [group, lecturer, room, other] = targets();
        assert_eq!(group.id, room.id);
        for (target, title) in [
            (group, "Вне сетки"),
            (lecturer, "Семинар по полям"),
            (room, "Стендовые измерения"),
            (other, "Термодинамика"),
        ] {
            let fixture = &weeks[&target.key()];
            assert!(
                fixture
                    .week()
                    .rows
                    .iter()
                    .flat_map(|r| r.cells.iter().flatten())
                    .any(|lesson| lesson.name == title)
            );
            for week in &fixture.weeks {
                assert_eq!(week.snapshot.key().target, target.key());
            }
        }
        assert_eq!(weeks.len(), 4);
    }

    #[test]
    fn errors_keep_local_results_and_success_can_be_empty() {
        let mut s = Search::new();
        s.query = "учебный".into();
        s.kind = Some(TargetType::Lecturer);
        let r = s.begin().unwrap();
        assert!(s.finish(r.clone(), respond(&r)));
        assert!(s.offline);
        assert_eq!(s.state.search_results().len(), 1);
        s.query = "zzzzzz".into();
        let r = s.begin().unwrap();
        assert!(s.finish(r.clone(), respond(&r)));
        assert!(s.state.search_error().is_some());
        s.kind = Some(TargetType::Room);
        let r = s.begin().unwrap();
        assert!(s.finish(r.clone(), respond(&r)));
        assert!(!s.offline);
        assert!(s.state.search_results().is_empty());
    }
}
