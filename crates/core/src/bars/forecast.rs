//! Local BARS grade forecasting and planning. Neither calculation mutates
//! academic records, normalized weights, or the user's session.
use super::{Activity, ActivityKind, Discipline};
use std::collections::BTreeMap;
use std::fmt;

pub const TARGET: f64 = 4.2;
const PLAN_EPSILON: f64 = 1e-8;
const FORECAST_EPSILON: f64 = 1e-9;
const MAX_COMBINATIONS: usize = 5;
const MAX_STATES: usize = 150_000;
const MAX_PATH_BYTES: usize = 24 * 1024 * 1024;
const MAX_PATH_WORK: usize = 96 * 1024 * 1024;
const SCORE_SCALE: f64 = 1_000_000.0;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ForecastError {
    NoControls,
    MissingWeight(String),
    InvalidMark(String),
    UnrecognizedMark(String),
    ZeroWeight,
    WeightsOverOne,
    BelowPrecision,
    TooManyStates,
}

impl fmt::Display for ForecastError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoControls => out.write_str("Нет контрольных мероприятий с весами для расчёта."),
            Self::MissingWeight(name) => {
                write!(out, "Некорректный или отсутствующий вес «{name}».")
            }
            Self::InvalidMark(name) => write!(out, "Оценка «{name}» вне шкалы от 0 до 5."),
            Self::UnrecognizedMark(name) => write!(
                out,
                "Результат «{name}» указан не числом. Прогноз недоступен."
            ),
            Self::ZeroWeight => out.write_str("Все веса контрольных мероприятий равны нулю."),
            Self::WeightsOverOne => {
                out.write_str("Сумма весов больше 100%. Проверьте данные БАРС.")
            }
            Self::BelowPrecision => {
                out.write_str("Вес одного из мероприятий слишком мал для точного прогноза.")
            }
            Self::TooManyStates => {
                out.write_str("Слишком много сочетаний весов для точного прогноза.")
            }
        }
    }
}

impl std::error::Error for ForecastError {}

pub fn should_show_forecast(assessment: &str) -> bool {
    let lower = assessment.to_lowercase();
    !lower.match_indices("по").any(|(index, token)| {
        let tail = &lower[index + token.len()..];
        let trimmed = tail.trim_start();
        trimmed.len() < tail.len() && trimmed.starts_with("совокупности")
    })
}

pub fn parse_weight(raw: &str) -> Option<f64> {
    let raw = raw.trim();
    let (number, percentage) = raw
        .strip_suffix('%')
        .map_or((raw, false), |text| (text.trim_end(), true));
    let ascii_digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let number = number.replace(',', ".");
    if !number.split_once('.').map_or_else(
        || ascii_digits(&number),
        |(a, b)| ascii_digits(a) && ascii_digits(b),
    ) {
        return None;
    }
    let value = number.parse::<f64>().ok()?;
    let weight = if percentage || value > 1.0 {
        value / 100.0
    } else {
        value
    };
    (0.0..=1.0).contains(&weight).then_some(weight)
}

/// Match Android's first numeric token (e.g. "2 / 03.10" or "4,5 (05.10)").
/// This helper also serves score rows, whose values need not be on a 0–5 scale.
pub fn activity_mark(activity: &Activity) -> Option<f64> {
    activity
        .mark_and_date
        .as_deref()?
        .replace(',', ".")
        .split(|c: char| c.is_whitespace() || c == '(' || c == '/')
        .find_map(|token| token.parse::<f32>().ok())
        .map(f64::from)
}

/// A textual grade is an official result, not an editable slot. Parse
/// only the leading token here so a numeric date after a textual grade
/// cannot accidentally act as its value.
fn assessment_mark(activity: &Activity) -> Result<Option<f64>, ()> {
    let value = activity.mark_and_date.as_deref().unwrap_or("").trim();
    if matches!(value, "" | "-" | "—" | "–") {
        return Ok(None);
    }
    value
        .split(|c: char| c.is_whitespace() || c == '(' || c == '/')
        .next()
        .and_then(|token| token.replace(',', ".").parse::<f32>().ok())
        .map(f64::from)
        .map(Some)
        .ok_or(())
}

pub fn format_weighted_sum(value: f64) -> String {
    format!("{:.2}", (value * 100.0).round() / 100.0).replace('.', ",")
}

#[derive(Clone, Debug)]
pub struct PlanSlot {
    /// Index in the full discipline's activity list, not the filtered list.
    pub activity_index: usize,
    pub name: String,
    pub week: Option<String>,
    pub weight: f64,
    pub actual_mark: Option<f64>,
}

fn control_slots(discipline: &Discipline) -> Result<(Vec<PlanSlot>, f64), ForecastError> {
    let mut slots = Vec::new();
    for (activity_index, activity) in discipline.activities.iter().enumerate() {
        if activity.kind != ActivityKind::Assessment {
            continue;
        }
        let name = if activity.name.trim().is_empty() {
            format!("КМ {}", slots.len() + 1)
        } else {
            activity.name.clone()
        };
        let weight = activity
            .weight
            .as_deref()
            .and_then(parse_weight)
            .ok_or_else(|| ForecastError::MissingWeight(name.clone()))?;
        let actual_mark = assessment_mark(activity)
            .map_err(|()| ForecastError::UnrecognizedMark(name.clone()))?;
        if actual_mark.is_some_and(|mark| !(0.0..=5.0).contains(&mark)) {
            return Err(ForecastError::InvalidMark(name));
        }
        slots.push(PlanSlot {
            activity_index,
            name,
            week: activity
                .week
                .as_deref()
                .filter(|w| !w.trim().is_empty())
                .map(str::to_owned),
            weight,
            actual_mark,
        });
    }
    let total = slots.iter().map(|slot| slot.weight).sum();
    if slots.is_empty() {
        Err(ForecastError::NoControls)
    } else if total == 0.0 {
        Err(ForecastError::ZeroWeight)
    } else if total > 1.0001 {
        Err(ForecastError::WeightsOverOne)
    } else {
        Ok((slots, total))
    }
}

#[derive(Debug)]
pub struct Forecast {
    pub current_sum: f64,
    pub total_weight: f64,
    pub completed: Vec<PlanSlot>,
    pub remaining: Vec<PlanSlot>,
    pub combinations: Vec<Combination>,
    pub truncated: bool,
}

#[derive(Debug)]
pub struct Combination {
    pub marks: Vec<u8>,
    pub weighted_sum: f64,
}

// The Android tie-breakers, in order, within the SAME attainable weighted sum.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Path {
    grade_sum: usize,
    fives: usize,
    marks: Vec<u8>,
}

pub fn calculate_forecast(discipline: &Discipline) -> Result<Forecast, ForecastError> {
    let (slots, total_weight) = control_slots(discipline)?;
    let (completed, remaining): (Vec<PlanSlot>, Vec<PlanSlot>) = slots
        .into_iter()
        .filter(|slot| slot.weight > 0.0)
        .partition(|slot| slot.actual_mark.is_some());
    let current_sum: f64 = completed
        .iter()
        .map(|slot| slot.weight * slot.actual_mark.unwrap())
        .sum();
    let mut forecast = Forecast {
        current_sum,
        total_weight,
        completed,
        remaining,
        combinations: Vec::new(),
        truncated: false,
    };
    let remaining = &forecast.remaining;
    let score = |marks: &[u8]| {
        current_sum
            + marks
                .iter()
                .zip(remaining)
                .map(|(&mark, slot)| f64::from(mark) * slot.weight)
                .sum::<f64>()
    };
    let maximum = current_sum + remaining.iter().map(|slot| slot.weight * 5.0).sum::<f64>();
    if maximum + FORECAST_EPSILON < TARGET {
        return Ok(forecast);
    }
    if remaining.is_empty() {
        forecast.combinations.push(Combination {
            marks: vec![],
            weighted_sum: current_sum,
        });
        return Ok(forecast);
    }
    let as_units = |value: f64| (value * SCORE_SCALE).round() as i64;
    let weights: Vec<_> = remaining.iter().map(|slot| as_units(slot.weight)).collect();
    if weights.contains(&0) {
        return Err(ForecastError::BelowPrecision);
    }
    let baseline = as_units(current_sum) + weights.iter().sum::<i64>() * 3;
    let target = as_units(TARGET);
    if baseline >= target {
        let marks = vec![3; remaining.len()];
        forecast.combinations.push(Combination {
            weighted_sum: score(&marks),
            marks,
        });
        return Ok(forecast);
    }

    // DP stores the weighted improvement above all threes and prunes states
    // whose best possible finish cannot reach the target. For a given score
    // retain only the cheapest paths; a suffix is the same for all of them.
    let mut suffix = vec![0; weights.len() + 1];
    for i in (0..weights.len()).rev() {
        suffix[i] = suffix[i + 1] + 2 * weights[i];
    }
    let mut best = baseline + suffix[0];
    let mut states = BTreeMap::from([(
        0,
        vec![Path {
            grade_sum: 0,
            fives: 0,
            marks: vec![],
        }],
    )]);
    let mut budget = MAX_PATH_WORK;
    for (i, &weight) in weights.iter().enumerate() {
        let mut next = BTreeMap::<i64, Vec<Path>>::new();
        // Keep the search finite even if a malformed document supplies
        // thousands of assessment activities and complex fractional weights.
        let limit = MAX_STATES.min(MAX_PATH_BYTES / ((i + 1) * MAX_COMBINATIONS));
        for (extra, paths) in states {
            for grade in 3..=5u8 {
                let key = extra + i64::from(grade - 3) * weight;
                let sum = baseline + key;
                if sum > best || sum + suffix[i + 1] < target {
                    continue;
                }
                if sum >= target {
                    best = sum;
                }
                let candidates = next.entry(key).or_default();
                budget = budget
                    .checked_sub((i + 1) * paths.len())
                    .ok_or(ForecastError::TooManyStates)?;
                for path in &paths {
                    let mut marks = path.marks.clone();
                    marks.push(grade);
                    let candidate = Path {
                        grade_sum: path.grade_sum + usize::from(grade),
                        fives: path.fives + usize::from(grade == 5),
                        marks,
                    };
                    if let Err(index) = candidates.binary_search(&candidate) {
                        candidates.insert(index, candidate);
                        if candidates.len() > MAX_COMBINATIONS {
                            candidates.pop();
                            forecast.truncated = true;
                        }
                    }
                }
                if next.len() > limit {
                    return Err(ForecastError::TooManyStates);
                }
            }
        }
        states = next;
    }
    if let Some((_, paths)) = states.range((target - baseline)..).next() {
        let least = &paths[0];
        forecast.combinations = paths
            .iter()
            .take_while(|path| path.grade_sum == least.grade_sum && path.fives == least.fives)
            .map(|path| Combination {
                weighted_sum: score(&path.marks),
                marks: path.marks.clone(),
            })
            .collect();
    }
    Ok(forecast)
}

#[derive(Debug)]
pub struct AutoPlan {
    pub slots: Vec<PlanSlot>,
    pub total_weight: f64,
    pub earned: f64,
    pub lower_bound: f64,
    pub upper_bound: f64,
    pub recommended: Vec<u8>,
}

impl AutoPlan {
    pub fn upcoming(&self) -> impl Iterator<Item = &PlanSlot> {
        self.slots.iter().filter(|slot| slot.actual_mark.is_none())
    }

    pub fn priorities(&self) -> Vec<&PlanSlot> {
        let mut upcoming: Vec<_> = self.upcoming().collect();
        let week = |slot: &PlanSlot| {
            slot.week
                .as_deref()
                .map(|week| {
                    week.chars()
                        .filter(char::is_ascii_digit)
                        .collect::<String>()
                })
                .and_then(|digits| digits.parse::<i32>().ok())
                .unwrap_or(i32::MAX)
        };
        upcoming.sort_by(|a, b| {
            b.weight
                .total_cmp(&a.weight)
                .then_with(|| week(a).cmp(&week(b)))
                .then_with(|| a.activity_index.cmp(&b.activity_index))
        });
        upcoming
    }

    pub fn can_reach_target(&self) -> bool {
        self.upper_bound + PLAN_EPSILON >= TARGET
    }

    pub fn baseline_meets_target(&self) -> bool {
        self.lower_bound + PLAN_EPSILON >= TARGET
    }
}

pub fn build_auto_plan(discipline: &Discipline) -> Result<AutoPlan, ForecastError> {
    let (slots, total_weight) = control_slots(discipline)?;
    let earned = slots
        .iter()
        .filter_map(|slot| slot.actual_mark.map(|mark| slot.weight * mark))
        .sum::<f64>();
    let upcoming: Vec<_> = slots
        .iter()
        .filter(|slot| slot.actual_mark.is_none())
        .collect();
    let lower_bound = earned + upcoming.iter().map(|slot| slot.weight * 3.0).sum::<f64>();
    let upper_bound = earned + upcoming.iter().map(|slot| slot.weight * 5.0).sum::<f64>();
    let mut recommended = vec![3; upcoming.len()];
    let mut sum = lower_bound;
    if sum + PLAN_EPSILON < TARGET {
        let mut order: Vec<_> = (0..upcoming.len()).collect();
        order.sort_by(|&a, &b| {
            upcoming[b]
                .weight
                .total_cmp(&upcoming[a].weight)
                .then_with(|| a.cmp(&b))
        });
        for index in order {
            // Different objective than forecast: minimum number of grade
            // increases, not the smallest weighted total above the threshold.
            while recommended[index] < 5 && sum + PLAN_EPSILON < TARGET {
                recommended[index] += 1;
                sum += upcoming[index].weight;
            }
        }
    }
    Ok(AutoPlan {
        slots,
        total_weight,
        earned,
        lower_bound,
        upper_bound,
        recommended,
    })
}

pub struct Scenario {
    pub sum: f64,
    pub gap: f64,
    pub reaches_target: bool,
    pub steps_above_three: usize,
}

fn valid_hypothetical(mark: &u8) -> bool {
    (3..=5).contains(mark)
}

pub fn assess_scenario(plan: &AutoPlan, marks: &[u8]) -> Option<Scenario> {
    if marks.len() != plan.recommended.len() || !marks.iter().all(valid_hypothetical) {
        return None;
    }
    let sum = plan.earned
        + marks
            .iter()
            .zip(plan.upcoming())
            .map(|(&mark, slot)| f64::from(mark) * slot.weight)
            .sum::<f64>();
    let gap = TARGET - sum;
    Some(Scenario {
        sum,
        gap: if gap < PLAN_EPSILON { 0.0 } else { gap },
        reaches_target: sum + PLAN_EPSILON >= TARGET,
        steps_above_three: marks.iter().map(|&mark| usize::from(mark - 3)).sum(),
    })
}

pub fn restore_scenario(text: &str, expected: usize) -> Option<Vec<u8>> {
    if expected == 0 {
        return text.is_empty().then(Vec::new);
    }
    let marks = text
        .split(',')
        .map(str::parse::<u8>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    (marks.len() == expected && marks.iter().all(valid_hypothetical)).then_some(marks)
}

// A scenario's complete storage key must also include its verified student
// and semester scope. This section only describes the discipline's inputs.
#[derive(Eq, PartialEq)]
pub struct ScenarioKey {
    name: String,
    forecast_visible: bool,
    controls: Vec<ControlInput>,
}

#[derive(Eq, PartialEq)]
struct ControlInput {
    name: String,
    week: Option<String>,
    weight: Option<u64>,
    mark: Result<Option<u64>, ()>,
}

pub fn scenario_key(discipline: &Discipline) -> ScenarioKey {
    let controls = discipline
        .activities
        .iter()
        .filter(|activity| activity.kind == ActivityKind::Assessment)
        .map(|activity| ControlInput {
            name: activity.name.clone(),
            week: activity.week.clone(),
            weight: activity
                .weight
                .as_deref()
                .and_then(parse_weight)
                .map(f64::to_bits),
            // Preserve a scenario through a date-only edit. Official mark
            // corrections, new marks and changed weights invalidate it.
            mark: assessment_mark(activity).map(|mark| mark.map(f64::to_bits)),
        })
        .collect();
    ScenarioKey {
        name: discipline.name.clone(),
        forecast_visible: should_show_forecast(&discipline.assessment),
        controls,
    }
}
