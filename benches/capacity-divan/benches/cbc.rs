use super::{BUDGET, Fixture};
use std::ffi::{CStr, c_char, c_double, c_int};
use std::time::{Duration, Instant};

unsafe extern "C" {
    fn Cbc_getVersion() -> *const c_char;
    fn capacity_cbc_solve(
        columns: c_int,
        weights: *const c_double,
        objective: *const c_double,
        capacity: c_double,
        fixed_count: c_int,
        seconds: c_double,
        solution: *mut c_double,
        score: *mut c_double,
    ) -> c_int;
}

pub(super) fn version() -> &'static str {
    // SAFETY: CBC returns a NUL-terminated version string with static storage.
    unsafe { CStr::from_ptr(Cbc_getVersion()) }
        .to_str()
        .unwrap()
}

struct Stage {
    objective: i64,
    selected: Vec<usize>,
}

fn run_stage(
    weights: &[f64],
    objective: &[f64],
    capacity: u32,
    count: Option<usize>,
    budget: Duration,
) -> Stage {
    assert_eq!(weights.len(), objective.len());
    let columns = c_int::try_from(weights.len()).unwrap();
    assert!(columns > 0 && columns <= c_int::MAX / 2);
    let fixed_count = count.map_or(-1, |count| c_int::try_from(count).unwrap());
    let mut solution = vec![0.0; weights.len()];
    let mut score = 0.0;
    // SAFETY: Both immutable slices and the writable solution have `columns`
    // elements, and the shim copies the result before deleting the CBC model.
    let result = unsafe {
        capacity_cbc_solve(
            columns,
            weights.as_ptr(),
            objective.as_ptr(),
            f64::from(capacity),
            fixed_count,
            budget.as_secs_f64(),
            solution.as_mut_ptr(),
            &mut score,
        )
    };
    assert_eq!(result, 0, "native CBC failed to return a proven optimum");
    assert!((score - score.round()).abs() < 1e-6);
    let selected = solution
        .into_iter()
        .enumerate()
        .filter_map(|(index, value)| {
            if value.abs() < 1e-6 {
                None
            } else {
                assert!((1.0 - value).abs() < 1e-6, "non-binary CBC decision");
                Some(index)
            }
        })
        .collect();
    Stage {
        objective: score.round() as i64,
        selected,
    }
}

pub(super) fn solve(fixture: &Fixture, expected: &[i64]) -> (u32, Vec<i64>, Vec<usize>) {
    let start = Instant::now();
    let weights: Vec<_> = fixture
        .rows
        .iter()
        .map(|&(weight, _)| f64::from(weight))
        .collect();
    let values: Vec<_> = fixture
        .rows
        .iter()
        .map(|&(_, value)| value as f64)
        .collect();
    let first = run_stage(&weights, &values, fixture.capacity, None, BUDGET);
    assert_eq!(first.objective, expected[0]);

    let selected = if fixture.orders {
        assert_eq!(first.objective as usize, first.selected.len());
        let remaining = BUDGET
            .checked_sub(start.elapsed())
            .expect("native CBC time budget");
        let second = run_stage(
            &weights,
            &weights,
            fixture.capacity,
            Some(first.selected.len()),
            remaining,
        );
        assert_eq!(second.objective, expected[1]);
        second.selected
    } else {
        first.selected
    };

    let (load, score) = fixture.witness(selected.iter().copied());
    assert_eq!(score, expected);
    (load, score, selected)
}
