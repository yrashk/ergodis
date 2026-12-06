use ergodis::capacity_selection::{solve, Choice, Error, Limits, Optimum, OptionScore};

fn option(weight: u32, scores: &[i64]) -> OptionScore {
    OptionScore {
        weight,
        score: scores.to_vec(),
    }
}

fn exhaustive(families: &[Vec<OptionScore>], capacity: u32, width: usize) -> (Vec<i64>, u32) {
    let Some((first, rest)) = families.split_first() else {
        return (vec![0; width], 0);
    };
    let mut best = exhaustive(rest, capacity, width);
    for option in first.iter().filter(|option| option.weight <= capacity) {
        let (mut score, tail_weight) = exhaustive(rest, capacity - option.weight, width);
        for (total, added) in score.iter_mut().zip(&option.score) {
            *total += added;
        }
        let weight = tail_weight + option.weight;
        if score > best.0 || (score == best.0 && weight < best.1) {
            best = (score, weight);
        }
    }
    best
}

fn check_witness(families: &[Vec<OptionScore>], capacity: u32, optimum: &Optimum) {
    let mut score = vec![0i128; optimum.score.len()];
    let mut weight = 0;
    let mut previous = None;
    for choice in &optimum.choices {
        assert!(previous.is_none_or(|family| family < choice.family));
        previous = Some(choice.family);
        let option = &families[choice.family][choice.option];
        weight += option.weight;
        for (total, gain) in score.iter_mut().zip(&option.score) {
            *total += i128::from(*gain);
        }
    }
    assert_eq!(weight, optimum.used_capacity);
    assert!(weight <= capacity);
    assert!(score
        .iter()
        .copied()
        .eq(optimum.score.iter().copied().map(i128::from)));
}

#[test]
fn agrees_with_exhaustive_multi_choice_selection() {
    let mut state = 17u32;
    let mut next = |limit| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 12) % limit
    };
    for _ in 0..250 {
        let capacity = next(11);
        let width = (next(3) + 1) as usize;
        let families: Vec<Vec<_>> = (0..next(7))
            .map(|_| {
                (0..next(4))
                    .map(|_| OptionScore {
                        weight: next(12),
                        score: (0..width).map(|_| i64::from(next(8)) - 3).collect(),
                    })
                    .collect()
            })
            .collect();
        let optimum = solve(capacity, width, &families, Limits::default()).unwrap();
        assert_eq!(
            (optimum.score.clone(), optimum.used_capacity),
            exhaustive(&families, capacity, width),
        );
        check_witness(&families, capacity, &optimum);
    }
}

#[test]
fn ties_keep_original_indices_and_prefer_less_capacity() {
    let families = [
        vec![option(100, &[50]), option(2, &[1]), option(2, &[1])],
        vec![option(2, &[1])],
    ];
    let optimum = solve(3, 1, &families, Limits::default()).unwrap();
    assert_eq!(
        optimum.choices,
        [Choice {
            family: 0,
            option: 1
        }]
    );

    let families = [vec![option(3, &[1]), option(2, &[1])]];
    let optimum = solve(u32::MAX, 1, &families, Limits::default()).unwrap();
    assert_eq!(optimum.used_capacity, 2);
    assert_eq!(
        optimum.choices,
        [Choice {
            family: 0,
            option: 1
        }]
    );
}

#[test]
fn validates_width_budgets_and_wide_intermediate_scores() {
    let limits = Limits::default();
    assert_eq!(solve(0, 0, &[], limits), Err(Error::ScoreWidth));
    assert_eq!(
        solve(0, 2, &[vec![option(0, &[1])]], limits),
        Err(Error::ScoreWidth)
    );
    let families = [
        vec![option(0, &[1, i64::MAX])],
        vec![option(0, &[1, 1])],
        vec![option(0, &[1, -1])],
    ];
    let optimum = solve(0, 2, &families, limits).unwrap();
    assert_eq!(optimum.score, [3, i64::MAX]);
    assert_eq!(optimum.choices.len(), 3);
    check_witness(&families, 0, &optimum);
    assert_eq!(
        solve(0, 2, &families[..2], limits),
        Err(Error::ScoreOverflow)
    );

    let limited = Limits {
        work_units: 1,
        ..limits
    };
    assert_eq!(solve(0, 2, &families, limited), Err(Error::WorkBudget));
    let limited = Limits {
        workspace_bytes: 1,
        ..limits
    };
    assert_eq!(solve(0, 2, &families, limited), Err(Error::WorkspaceBudget));
}

#[test]
fn work_budget_charges_overweight_options() {
    let limits = Limits {
        work_units: 10,
        ..Limits::default()
    };
    assert!(solve(0, 1, &[vec![option(1, &[1])]], limits).is_ok());
    assert_eq!(
        solve(0, 1, &[vec![option(1, &[1]), option(1, &[1])]], limits),
        Err(Error::WorkBudget),
    );
}

#[test]
fn inactive_families_leave_no_table_rows_and_keep_original_indices() {
    let mut families = vec![Vec::new(); 8_000];
    families[2_000] = vec![option(20_000, &[9])];
    families[4_000] = vec![option(20_000, &[9]), option(9_999, &[2])];
    families[6_000] = vec![option(20_000, &[9])];
    // Force a GCD of one so this case tests row elimination independently.
    families[4_000].push(option(10_000, &[1]));
    let optimum = solve(10_000, 1, &families, Limits::default()).unwrap();
    assert_eq!(optimum.score, [2]);
    assert_eq!(optimum.used_capacity, 9_999);
    assert_eq!(
        optimum.choices,
        [Choice {
            family: 4_000,
            option: 1
        }]
    );
    check_witness(&families, 10_000, &optimum);

    families[6_000][0].score.clear();
    assert_eq!(
        solve(10_000, 1, &families, Limits::default()),
        Err(Error::ScoreWidth)
    );
}

#[test]
fn common_weight_factor_preserves_original_capacity_and_zero_weight_options() {
    let families = [
        vec![option(10_000_000, &[2])],
        vec![option(10_000_000, &[5])],
        vec![option(0, &[1]), option(10_000_003, &[20])],
    ];
    let capacity = 10_000_001;
    let optimum = solve(capacity, 1, &families, Limits::default()).unwrap();
    assert_eq!(optimum.score, [6]);
    assert_eq!(optimum.used_capacity, 10_000_000);
    assert_eq!(
        optimum.choices,
        [
            Choice {
                family: 1,
                option: 0
            },
            Choice {
                family: 2,
                option: 0
            }
        ]
    );
    check_witness(&families, capacity, &optimum);
}

#[test]
fn packed_choices_overwrite_and_read_across_word_boundaries() {
    let families = [
        vec![option(0, &[1])],
        vec![
            option(90, &[2]),
            option(21, &[2]),
            option(22, &[1]),
            option(21, &[5]),
            option(21, &[10]),
            option(21, &[10]),
        ],
    ];
    let optimum = solve(23, 1, &families, Limits::default()).unwrap();
    assert_eq!(optimum.score, [11]);
    assert_eq!(
        optimum.choices,
        [
            Choice {
                family: 0,
                option: 0
            },
            Choice {
                family: 1,
                option: 4
            }
        ]
    );
    check_witness(&families, 23, &optimum);
}

#[test]
fn singleton_traceback_fits_a_small_workspace() {
    let families: Vec<_> = (0..256)
        .map(|index| vec![option(2 + index % 2, &[1])])
        .collect();
    let limits = Limits {
        workspace_bytes: 64 * 1024,
        ..Limits::default()
    };
    let optimum = solve(512, 1, &families, limits).unwrap();
    assert_eq!(optimum.score, [213]);
    assert_eq!(optimum.used_capacity, 511);
    check_witness(&families, 512, &optimum);
}

#[test]
fn singleton_rank_matches_general_traceback() {
    let mut state = 293u32;
    let mut next = |limit| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) % limit
    };
    let limits = Limits::default();
    for _ in 0..300 {
        let width = (1 + next(2)) as usize;
        let factor = 1 + next(8);
        let capacity = next(180) * factor + next(factor);
        let families: Vec<Vec<_>> = (0..next(70))
            .map(|_| {
                if next(5) == 0 {
                    return Vec::new();
                }
                let mut family = vec![OptionScore {
                    weight: next(100) * factor,
                    score: (0..width).map(|_| i64::from(next(13)) - 6).collect(),
                }];
                if next(4) == 0 {
                    family.push(option(capacity + 1, &vec![1; width]));
                }
                family
            })
            .collect();
        let optimum = solve(capacity, width, &families, limits).unwrap();
        let mut padded = families.clone();
        for option in padded.iter_mut().flatten() {
            option.score.resize(3, 0);
        }
        let mut general = solve(capacity, 3, &padded, limits).unwrap();
        general.score.truncate(width);
        assert_eq!(optimum, general);
        check_witness(&families, capacity, &optimum);
    }
}

#[cfg(feature = "cli")]
#[test]
fn command_returns_lexicographic_optimum_or_a_budget_error() {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let request = br#"{
        "capacity": 10,
        "priorities": 2,
        "families": [
            [{"weight":4,"score":[1,4]}],
            [{"weight":4,"score":[1,4]}],
            [{"weight":6,"score":[1,6]}]
        ]
    }"#;
    let run = |extra: &[&str]| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ergodis"))
            .args(["capacity-select", "--input", "-"])
            .args(extra)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(request).unwrap();
        child.wait_with_output().unwrap()
    };

    let output = run(&[]);
    assert!(output.status.success(), "{:?}", output.stderr);
    let answer: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(answer["status"], "optimal");
    assert_eq!(answer["score"], serde_json::json!([2, 10]));
    assert_eq!(answer["used_capacity"], 10);
    assert_eq!(
        answer["choices"],
        serde_json::json!([{"family":0,"option":0},{"family":2,"option":0}])
    );

    let refused = run(&["--work-units", "1"]);
    assert!(!refused.status.success());
    assert!(refused.stdout.is_empty());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("exceeds the work budget"));
}
