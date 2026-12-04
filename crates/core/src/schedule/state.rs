use super::{
    RemoteError, ScheduleProfile, ScheduleSource, ScheduleWeek, Target, TargetType, VisibleWeek,
    WeekKey, should_query_server,
};
use std::time::Duration;

/// An opaque completion token. Cloning permits workers to keep request data;
/// only the first matching completion can change the view.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchRequest {
    generation: u64,
    pub query: String,
    pub kind: Option<TargetType>,
}

impl SearchRequest {
    pub const TYPING_DEBOUNCE: Duration = Duration::from_millis(170);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WeekRequest {
    generation: u64,
    pub key: WeekKey,
    force_network: bool,
}

#[derive(Default)]
pub struct ScheduleState {
    generation: u64,
    pending_search: Option<SearchRequest>,
    search_results: Vec<Target>,
    search_error: Option<RemoteError>,
    pending_week: Option<WeekRequest>,
    visible_week: Option<VisibleWeek>,
    week_error: Option<RemoteError>,
}

impl ScheduleState {
    fn next_generation(&mut self) -> u64 {
        self.generation = self
            .generation
            .checked_add(1)
            .expect("schedule request counter exhausted");
        self.generation
    }

    /// Synchronously publishes offline matches, then returns optional remote work.
    /// The caller debounces typing and immediately dispatches explicit filters/submits.
    pub fn begin_search(
        &mut self,
        query: &str,
        kind: Option<TargetType>,
        profile: &ScheduleProfile,
    ) -> Option<SearchRequest> {
        let query = query.trim();
        self.pending_search = None;
        self.search_results = profile.local_search(query, kind);
        self.search_error = None;
        if !should_query_server(query, kind) {
            return None;
        }
        let request = SearchRequest {
            generation: self.next_generation(),
            query: query.into(),
            kind,
        };
        self.pending_search = Some(request.clone());
        Some(request)
    }

    /// Returns true only for the current request. Persist successful discovery
    /// via ScheduleProfile::remember_targets on the owning state path.
    pub fn finish_search(
        &mut self,
        request: SearchRequest,
        result: Result<Vec<Target>, RemoteError>,
        profile: &ScheduleProfile,
    ) -> bool {
        if self.pending_search.as_ref() != Some(&request) {
            return false;
        }
        self.pending_search = None;
        match result {
            Ok(mut remote) => {
                remote.append(&mut self.search_results);
                self.search_results = profile.rank(&remote, &request.query, request.kind, true);
            }
            Err(error) if self.search_results.is_empty() => self.search_error = Some(error),
            Err(_) => (),
        }
        true
    }

    pub fn search_results(&self) -> &[Target] {
        &self.search_results
    }
    pub const fn search_error(&self) -> Option<RemoteError> {
        self.search_error
    }
    pub const fn search_pending(&self) -> bool {
        self.pending_search.is_some()
    }

    /// Provide a worker-loaded cache snapshot, if any. Historical cache hits
    /// need no request; startup/current or manual refresh uses force_network.
    pub fn begin_week(
        &mut self,
        key: WeekKey,
        cached: Option<ScheduleWeek>,
        force_network: bool,
    ) -> Option<WeekRequest> {
        self.pending_week = None;
        self.week_error = None;
        let cached = cached.filter(|value| value.key() == key && value.usable());
        if let Some(week) = cached {
            self.visible_week = Some(VisibleWeek {
                week,
                source: ScheduleSource::Cache,
            });
        } else if self
            .visible_week
            .as_ref()
            .is_some_and(|v| v.week.key() != key)
        {
            self.visible_week = None;
        }
        if self.visible_week.is_some() && !force_network {
            return None;
        }
        let request = WeekRequest {
            generation: self.next_generation(),
            key,
            force_network,
        };
        self.pending_week = Some(request);
        Some(request)
    }

    /// Accept a worker's cache result only for the current request. A historical
    /// cache hit consumes the token; startup/manual refresh leaves it pending.
    pub fn apply_week_cache(&mut self, request: WeekRequest, week: ScheduleWeek) -> bool {
        if self.pending_week != Some(request) || week.key() != request.key || !week.usable() {
            return false;
        }
        if self
            .visible_week
            .as_ref()
            .is_none_or(|visible| visible.week.fetched_at_ms <= week.fetched_at_ms)
        {
            self.visible_week = Some(VisibleWeek {
                week,
                source: ScheduleSource::Cache,
            });
        }
        if !request.force_network {
            self.pending_week = None;
        }
        true
    }

    pub fn finish_week(
        &mut self,
        request: WeekRequest,
        result: Result<ScheduleWeek, RemoteError>,
    ) -> bool {
        if self.pending_week != Some(request) {
            return false;
        }
        self.pending_week = None;
        match result {
            Ok(week) if week.key() == request.key && week.usable() => {
                self.visible_week = Some(VisibleWeek {
                    week,
                    source: ScheduleSource::Network,
                });
            }
            Ok(_) => self.week_error = Some(RemoteError::InvalidPayload),
            Err(error) => self.week_error = Some(error),
        }
        true
    }

    pub fn visible_week(&self) -> Option<&VisibleWeek> {
        self.visible_week.as_ref()
    }
    pub const fn week_error(&self) -> Option<RemoteError> {
        self.week_error
    }
    pub const fn week_pending(&self) -> bool {
        self.pending_week.is_some()
    }
}
