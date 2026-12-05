use super::timetable::{abbreviate_subject, subject_key};
use super::{Target, TargetKey, TargetType};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

const INDEX_LIMIT: usize = 750;
const RECENT_LIMIT: usize = 12;
const RESULT_LIMIT: usize = 60;

/// Preserve Android's remote gate (counts UTF-16 code units).
pub fn should_query_server(query: &str, kind: Option<TargetType>) -> bool {
    match query.trim().encode_utf16().count() {
        0 => false,
        1 => kind.is_some(),
        _ => true,
    }
}

fn normalize(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|ch| match ch {
            'ё' => 'е',
            ch if ch.is_alphabetic() || ch.is_numeric() => ch,
            _ => ' ',
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn compact_code(normalized: &str) -> String {
    normalized
        .chars()
        .filter(|ch| *ch != ' ')
        .map(|ch| match ch {
            'a' => 'а',
            'b' => 'в',
            'c' => 'с',
            'e' => 'е',
            'h' => 'н',
            'k' => 'к',
            'm' => 'м',
            'o' => 'о',
            'p' => 'р',
            't' => 'т',
            'x' => 'х',
            'y' => 'у',
            _ => ch,
        })
        .collect()
}

/// A lesson names its lecturer or room without an ID. Return only plausible
/// exact candidates and leave any ambiguity for the user to resolve.
pub fn related_targets(query: &str, kind: TargetType, candidates: &[Target]) -> Vec<Target> {
    let normalized = normalize(&subject_key(query));
    if normalized.is_empty() {
        return Vec::new();
    }
    let room_code = compact_code(&normalized);
    let mut seen = HashSet::new();
    candidates
        .iter()
        .filter(|target| target.kind == kind && target.usable())
        .filter(|target| {
            let name = normalize(&subject_key(&target.name));
            match kind {
                TargetType::Lecturer => {
                    let mut full = name.split_whitespace();
                    normalized.split_whitespace().all(|part| {
                        full.next().is_some_and(|word| {
                            part == word || (part.chars().count() == 1 && word.starts_with(part))
                        })
                    })
                }
                TargetType::Room => compact_code(&name) == room_code,
                _ => false,
            }
        })
        .filter(|target| seen.insert(target.key()))
        .cloned()
        .collect()
}

fn limited_distance(left: &str, right: &str) -> usize {
    let l: Vec<_> = left.encode_utf16().collect();
    let r: Vec<_> = right.encode_utf16().collect();
    if l.len().abs_diff(r.len()) > 2 {
        return 3;
    }
    let mut previous: Vec<_> = (0..=r.len()).collect();
    let mut current = vec![0; r.len() + 1];
    for (i, a) in l.into_iter().enumerate() {
        current[0] = i + 1;
        for (j, b) in r.iter().enumerate() {
            current[j + 1] = (current[j] + 1)
                .min(previous[j + 1] + 1)
                .min(previous[j] + usize::from(a != *b));
        }
        if current.iter().all(|value| *value > 2) {
            return 3;
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[r.len()]
}

fn score(target: &Target, needle: &str) -> i32 {
    if needle.is_empty() {
        return 0;
    }
    let name = normalize(&target.name);
    let detail = normalize(&target.description);
    let words = || name.split_whitespace();
    let mut score = if name == needle {
        1000
    } else if name
        .strip_prefix(needle)
        .is_some_and(|s| s.starts_with(' '))
    {
        935
    } else if name.starts_with(needle) {
        900
    } else if words().any(|word| word == needle) {
        840
    } else if words().any(|word| word.starts_with(needle)) {
        780
    } else if name.contains(needle) {
        690
    } else if needle.split_whitespace().all(|part| name.contains(part)) {
        635
    } else if detail.starts_with(needle) {
        510
    } else if detail.contains(needle) {
        425
    } else {
        -1
    };
    if matches!(target.kind, TargetType::Group | TargetType::Room) {
        let compact_name = compact_code(&name);
        let compact_query = compact_code(needle);
        let match_score = if compact_name == compact_query {
            980
        } else if compact_name.starts_with(&compact_query) {
            875
        } else if compact_name.contains(&compact_query) {
            640
        } else {
            -1
        };
        score = score.max(match_score);
    }
    let length = needle.encode_utf16().count();
    if score < 0 && length >= 4 && !needle.contains(' ') {
        let distance = words()
            .map(|word| limited_distance(needle, word))
            .min()
            .unwrap_or(3);
        if distance <= if length >= 7 { 2 } else { 1 } {
            score = 320 - distance as i32 * 65;
        }
    }
    score
}

pub fn rank_targets(
    targets: &[Target],
    query: &str,
    kind: Option<TargetType>,
    favorites: &[TargetKey],
    recent: &[TargetKey],
    include_unmatched: bool,
) -> Vec<Target> {
    rank_with_favorite_matches(
        targets,
        query,
        kind,
        favorites,
        recent,
        include_unmatched,
        &HashSet::new(),
    )
}

fn rank_with_favorite_matches(
    targets: &[Target],
    query: &str,
    kind: Option<TargetType>,
    favorites: &[TargetKey],
    recent: &[TargetKey],
    include_unmatched: bool,
    matching_favorites: &HashSet<TargetKey>,
) -> Vec<Target> {
    let needle = normalize(query);
    let pinned: HashSet<_> = favorites.iter().copied().collect();
    let recent: HashSet<_> = recent.iter().copied().collect();
    let mut seen = HashSet::new();
    let mut ranked: Vec<_> = targets
        .iter()
        .filter(|t| kind.is_none_or(|k| k == t.kind) && seen.insert(t.key()))
        .filter_map(|target| {
            let base = score(target, &needle);
            let base = if matching_favorites.contains(&target.key()) {
                base.max(690)
            } else {
                base
            };
            let result = if base < 0 {
                if !include_unmatched {
                    return None;
                }
                0
            } else {
                base + if pinned.contains(&target.key()) {
                    65
                } else {
                    0
                } + if recent.contains(&target.key()) {
                    35
                } else {
                    0
                }
            };
            Some((-result, target.kind, target.name.to_lowercase(), target))
        })
        .collect();
    ranked.sort_by(|a, b| (&a.0, &a.1, &a.2).cmp(&(&b.0, &b.1, &b.2)));
    ranked
        .into_iter()
        .take(RESULT_LIMIT)
        .map(|row| row.3.clone())
        .collect()
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Favorite {
    pub target: Target,
    custom_name: Option<String>,
}

impl Favorite {
    pub fn name(&self) -> &str {
        self.custom_name.as_deref().unwrap_or(&self.target.name)
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct ScheduleProfile {
    selected: Option<Target>,
    favorites: Vec<Favorite>,
    recent: Vec<Target>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    subject_aliases: BTreeMap<String, String>,
    #[serde(default, skip_serializing)]
    // Read the original combined format, but no longer write it.
    pub(super) index: Vec<Target>,
}

impl ScheduleProfile {
    pub fn selected(&self) -> Option<&Target> {
        self.selected.as_ref()
    }
    pub fn favorites(&self) -> &[Favorite] {
        &self.favorites
    }
    pub fn recent(&self) -> &[Target] {
        &self.recent
    }

    pub fn subject_alias(&self, official_name: &str) -> Option<&str> {
        self.subject_aliases
            .get(&subject_key(official_name))
            .map(String::as_str)
            .filter(|alias| !alias.trim().is_empty())
    }

    /// An empty alias restores the automatic abbreviation for that subject.
    pub fn set_subject_alias(&mut self, official_name: &str, alias: &str) {
        let key = subject_key(official_name);
        if key.is_empty() {
            return;
        }
        let alias = alias.trim();
        if alias.is_empty() {
            self.subject_aliases.remove(&key);
        } else {
            let mut end = 0;
            let mut units = 0;
            for (index, ch) in alias.char_indices() {
                units += ch.len_utf16();
                if units > 32 {
                    break;
                }
                end = index + ch.len_utf8();
            }
            self.subject_aliases.insert(key, alias[..end].to_owned());
        }
    }

    pub fn compact_subject(&self, official_name: &str) -> String {
        self.subject_alias(official_name)
            .map_or_else(|| abbreviate_subject(official_name), str::to_owned)
    }

    pub fn select(&mut self, target: Target) {
        if !target.usable() {
            return;
        }
        self.recent.retain(|entry| entry.key() != target.key());
        self.recent.insert(0, target.clone());
        self.recent.truncate(RECENT_LIMIT);
        self.selected = Some(target);
    }

    pub fn toggle_favorite(&mut self, target: Target) {
        if !target.usable() {
            return;
        }
        if let Some(i) = self
            .favorites
            .iter()
            .position(|f| f.target.key() == target.key())
        {
            self.favorites.remove(i);
        } else {
            self.favorites.push(Favorite {
                target,
                custom_name: None,
            });
        }
    }

    pub fn rename_favorite(&mut self, key: TargetKey, name: &str) {
        if let Some(f) = self.favorites.iter_mut().find(|f| f.target.key() == key) {
            let trimmed = name.trim();
            f.custom_name = (!trimmed.is_empty() && trimmed != f.target.name)
                .then(|| trimmed.chars().take(80).collect());
        }
    }

    pub fn remember_targets(&mut self, newest: &[Target]) {
        let mut seen = HashSet::new();
        self.index = newest
            .iter()
            .chain(&self.index)
            .filter(|target| target.usable() && seen.insert(target.key()))
            .take(INDEX_LIMIT)
            .cloned()
            .collect();
    }

    /// The Android favorites lane uses case-insensitive substring matching
    /// and preserves saved order. Empty queries show all favorites of the chosen type.
    pub fn matching_favorites(&self, query: &str, kind: Option<TargetType>) -> Vec<&Favorite> {
        let needle = query.trim().to_lowercase();
        self.favorites
            .iter()
            .filter(|favorite| {
                let target = &favorite.target;
                kind.is_none_or(|kind| target.kind == kind)
                    && (needle.is_empty()
                        || [
                            target.name.as_str(),
                            target.description.as_str(),
                            target.kind.display_name(),
                            favorite.name(),
                        ]
                        .iter()
                        .any(|field| field.to_lowercase().contains(&needle)))
            })
            .collect()
    }

    pub fn local_search(&self, query: &str, kind: Option<TargetType>) -> Vec<Target> {
        if query.trim().is_empty() {
            return Vec::new();
        }
        let targets: Vec<_> = self
            .index
            .iter()
            .chain(self.favorites.iter().map(|f| &f.target))
            .chain(&self.recent)
            .cloned()
            .collect();
        self.rank(&targets, query, kind, false)
    }

    pub(super) fn rank(
        &self,
        candidates: &[Target],
        query: &str,
        kind: Option<TargetType>,
        remote: bool,
    ) -> Vec<Target> {
        let pinned: Vec<_> = self.favorites.iter().map(|f| f.target.key()).collect();
        let recent: Vec<_> = self.recent.iter().map(Target::key).collect();
        let matching = self
            .matching_favorites(query, kind)
            .into_iter()
            .map(|favorite| favorite.target.key())
            .collect();
        rank_with_favorite_matches(candidates, query, kind, &pinned, &recent, remote, &matching)
    }

    pub(super) fn sanitize(&mut self) {
        self.selected = self.selected.take().filter(Target::usable);
        let mut seen = HashSet::new();
        self.favorites
            .retain(|f| f.target.usable() && seen.insert(f.target.key()));
        seen.clear();
        self.recent.retain(|t| t.usable() && seen.insert(t.key()));
        self.recent.truncate(RECENT_LIMIT);
        self.remember_targets(&[]);
    }
}
