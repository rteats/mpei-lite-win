use mpei_core::bars::forecast::{
    ForecastError, assess_scenario, build_auto_plan, calculate_forecast, format_weighted_sum,
    parse_weight, restore_scenario, scenario_key, should_show_forecast,
};
use mpei_core::bars::{Activity, ActivityKind, Discipline};

fn control(name: &str, weight: Option<&str>, mark: Option<&str>, week: Option<&str>) -> Activity {
    Activity {
        kind: ActivityKind::Assessment,
        name: name.into(),
        weight: weight.map(str::to_owned),
        week: week.map(str::to_owned),
        mark_and_date: mark.map(str::to_owned),
    }
}

fn discipline(activities: &[Activity]) -> Discipline {
    Discipline {
        name: "Электротехника".into(),
        instructor: String::new(),
        assessment: "Экзамен".into(),
        activities: activities.to_vec(),
    }
}

fn approximately(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-6,
        "got {actual}, expected {expected}"
    );
}

#[test]
fn accepts_android_weight_formats_and_hides_aggregate_assessments() {
    for s in ["0,25", "0.25", "25%", "25", "25 %"] {
        assert_eq!(parse_weight(s), Some(0.25), "{s}");
    }
    for (source, expected) in [
        ("100%", 1.0),
        ("1", 1.0),
        ("1%", 0.01),
        ("2", 0.02),
        ("25.5", 0.255),
        ("0", 0.0),
    ] {
        assert_eq!(parse_weight(source), Some(expected), "{source}");
    }
    for s in [
        "нет", "105%", "-1", "-25%", "-0.25", "+0.5", ".5", "0.5e0", "0.", "2 5",
    ] {
        assert_eq!(parse_weight(s), None, "{s}");
    }
    for s in [
        "Зачёт (по совокупности)",
        "ЭКЗАМЕН (ПО  СОВОКУПНОСТИ)",
        "Зачет по совокупности",
    ] {
        assert!(!should_show_forecast(s), "{s}");
    }
    for s in ["Экзамен", "Зачёт", ""] {
        assert!(should_show_forecast(s), "{s}");
    }
    assert_eq!(format_weighted_sum(4.2), "4,20");
}

#[test]
fn forecast_selects_exact_smallest_score_and_applies_ties_after_score() {
    let exact = calculate_forecast(&discipline(&[
        control("Уже оценено", Some("0,25"), Some("5 / 03.10"), None),
        control("Следующий КМ", Some("35"), None, None),
        control("Экзамен", Some("40%"), None, None),
    ]))
    .unwrap();
    approximately(exact.current_sum, 1.25);
    approximately(exact.total_weight, 1.0);
    assert_eq!(exact.completed[0].actual_mark, Some(5.0));
    assert_eq!(exact.remaining[0].name, "Следующий КМ");
    assert_eq!(exact.combinations.len(), 1);
    assert_eq!(exact.combinations[0].marks, [5, 3]);
    approximately(exact.combinations[0].weighted_sum, 4.2);

    let over = calculate_forecast(&discipline(&[
        control("Первое", Some("50%"), None, None),
        control("Второе", Some("50%"), None, None),
    ]))
    .unwrap();
    assert_eq!(
        over.combinations
            .iter()
            .map(|c| c.marks.as_slice())
            .collect::<Vec<_>>(),
        [&[4, 5][..], &[5, 4][..]]
    );
    assert!(over.combinations.iter().all(|c| c.weighted_sum == 4.5));

    let tied = calculate_forecast(&discipline(&[
        control("Получено", Some("40%"), Some("5"), None),
        control("КМ 2", Some("30%"), None, None),
        control("КМ 3", Some("30%"), None, None),
    ]))
    .unwrap();
    assert_eq!(tied.combinations.len(), 1);
    assert_eq!(tied.combinations[0].marks, [4, 4]);
    approximately(tied.combinations[0].weighted_sum, 4.4);
}

#[test]
fn automatic_plan_minimizes_grade_steps_instead_of_exact_weighted_score() {
    let input = discipline(&[
        control("Небольшой КМ", Some("20%"), None, Some("4")),
        control("Средний КМ", Some("30%"), None, Some("5")),
        control("Ключевой КМ", Some("50%"), None, Some("6")),
    ]);
    let plan = build_auto_plan(&input).unwrap();
    assert_eq!(plan.recommended, [3, 4, 5]);
    assert_eq!(plan.priorities()[0].name, "Ключевой КМ");
    let recommended = assess_scenario(&plan, &plan.recommended).unwrap();
    approximately(recommended.sum, 4.3);
    assert!(recommended.reaches_target);
    assert_eq!(recommended.steps_above_three, 3);
    assert!(!assess_scenario(&plan, &[3, 3, 5]).unwrap().reaches_target);
    let forecast = calculate_forecast(&input).unwrap();
    assert_eq!(forecast.combinations[0].marks, [4, 3, 5]);
    approximately(forecast.combinations[0].weighted_sum, 4.2);
}

#[test]
fn fixed_low_marks_and_partial_weights_are_not_corrected_or_renormalized() {
    let input = discipline(&[
        control("Плохо", Some("25%"), Some("2 / 03.10"), None),
        control("Следующий", Some("75%"), None, None),
    ]);
    let result = calculate_forecast(&input).unwrap();
    assert_eq!(result.combinations[0].marks, [5]);
    assert_eq!(result.completed[0].actual_mark, Some(2.0));
    approximately(result.current_sum, 0.5);
    approximately(result.combinations[0].weighted_sum, 4.25);
    let plan = build_auto_plan(&input).unwrap();
    assert_eq!(plan.recommended, [5]);
    assert!(!assess_scenario(&plan, &[4]).unwrap().reaches_target);
    assert!(assess_scenario(&plan, &[5, 5]).is_none());
    assert!(assess_scenario(&plan, &[2]).is_none());

    let partial = discipline(&[control("Известный КМ", Some("70%"), None, None)]);
    let plan = build_auto_plan(&partial).unwrap();
    assert!(!plan.can_reach_target());
    approximately(plan.total_weight, 0.7);
    approximately(plan.upper_bound, 3.5);
    assert!(
        calculate_forecast(&partial)
            .unwrap()
            .combinations
            .is_empty()
    );
}

#[test]
fn impossible_complete_and_already_safe_forecasts_are_distinct() {
    let planned = |mark| {
        discipline(&[
            control("Получено", Some("90%"), Some(mark), None),
            control("Осталось", Some("10%"), None, None),
        ])
    };
    let impossible = planned("2");
    let forecast = calculate_forecast(&impossible).unwrap();
    assert!(forecast.combinations.is_empty());
    approximately(forecast.current_sum, 1.8);
    let plan = build_auto_plan(&impossible).unwrap();
    assert!(!plan.can_reach_target());
    assert_eq!(plan.recommended, [5]);
    approximately(plan.upper_bound, 2.3);

    let safe = planned("5");
    let plan = build_auto_plan(&safe).unwrap();
    assert!(plan.baseline_meets_target());
    assert_eq!(plan.recommended, [3]);
    let forecast = calculate_forecast(&safe).unwrap();
    assert_eq!(forecast.combinations[0].marks, [3]);
    approximately(forecast.combinations[0].weighted_sum, 4.8);

    let all = discipline(&[
        control("Первое", Some("50"), Some("5"), None),
        control("Второе", Some("50"), Some("4"), None),
    ]);
    let final_result = calculate_forecast(&all).unwrap();
    assert!(final_result.remaining.is_empty());
    assert!(final_result.combinations[0].marks.is_empty());
    approximately(final_result.combinations[0].weighted_sum, 4.5);
}

#[test]
fn rejected_inputs_explain_missing_excess_zero_and_invalid_marks() {
    for (input, expected) in [
        (discipline(&[]), ForecastError::NoControls),
        (
            discipline(&[control("КМ 1", None, None, None)]),
            ForecastError::MissingWeight("КМ 1".into()),
        ),
        (
            discipline(&[
                control("КМ 1", Some("80%"), None, None),
                control("КМ 2", Some("80%"), None, None),
            ]),
            ForecastError::WeightsOverOne,
        ),
        (
            discipline(&[control("КМ 1", Some("0"), None, None)]),
            ForecastError::ZeroWeight,
        ),
        (
            discipline(&[control("КМ 1", Some("100%"), Some("6"), None)]),
            ForecastError::InvalidMark("КМ 1".into()),
        ),
    ] {
        assert_eq!(calculate_forecast(&input).unwrap_err(), expected);
        assert_eq!(build_auto_plan(&input).unwrap_err(), expected);
    }
    let input = discipline(&[
        control("Обычный КМ", Some("100%"), None, None),
        control("Без влияния", Some("0"), None, None),
    ]);
    let plan = build_auto_plan(&input).unwrap();
    assert_eq!(plan.recommended, [5, 3]);
    assert_eq!(plan.priorities()[1].weight, 0.0);
}

#[test]
fn scenario_keys_change_only_when_relevant_official_inputs_change() {
    let before = discipline(&[
        control("Готово", Some("50%"), Some("5 / 03.10"), None),
        control("Дальше", Some("50%"), None, Some("5")),
    ]);
    let plan = build_auto_plan(&before).unwrap();
    assert_eq!(
        plan.priorities()
            .iter()
            .map(|slot| slot.name.as_str())
            .collect::<Vec<_>>(),
        ["Дальше"]
    );
    approximately(plan.lower_bound, 4.0);
    assert_eq!(plan.recommended, [4]);
    assert_eq!(restore_scenario("5,4", 2), Some(vec![5, 4]));
    assert_eq!(restore_scenario("", 0), Some(vec![]));
    assert_eq!(restore_scenario("7,4", 2), None);
    assert_eq!(restore_scenario("4,4", 3), None);
    assert_eq!(restore_scenario("not_grades", 2), None);
    let mut after = before.clone();
    after.activities[0].mark_and_date = Some("5 / 04.10".into());
    assert!(scenario_key(&before) == scenario_key(&after));
    after.activities[0].mark_and_date = Some("4 / 04.10".into());
    assert!(scenario_key(&before) != scenario_key(&after));
    after.activities[0].weight = Some("45".into());
    assert!(scenario_key(&before) != scenario_key(&after));
    let mut after = before.clone();
    after.activities[1].mark_and_date = Some("5".into());
    assert!(scenario_key(&before) != scenario_key(&after));
    let mut after = before.clone();
    after.activities[1].weight = Some("45".into());
    assert!(scenario_key(&before) != scenario_key(&after));
}

#[test]
fn textual_official_results_are_not_ungraded_even_when_followed_by_a_numeric_date() {
    for mark in [
        "Зачтено",
        "Незачёт / 04.10",
        "Зачтено (03.10)",
        "Зачтено 03.10",
    ] {
        let input = discipline(&[control("КМ", Some("100%"), Some(mark), None)]);
        assert_eq!(
            build_auto_plan(&input).unwrap_err(),
            ForecastError::UnrecognizedMark("КМ".into())
        );
        assert_eq!(
            calculate_forecast(&input).unwrap_err(),
            ForecastError::UnrecognizedMark("КМ".into())
        );
        assert!(
            scenario_key(&input)
                != scenario_key(&discipline(&[control("КМ", Some("100%"), None, None),]))
        );
    }

    for mark in [None, Some(" "), Some("-"), Some("—"), Some("–")] {
        let input = discipline(&[control("КМ", Some("100%"), mark, None)]);
        assert_eq!(build_auto_plan(&input).unwrap().recommended, [5]);
    }
}
