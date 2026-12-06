use divan::{Bencher, black_box};
use ergodis::capacity_selection::{Limits, OptionScore, solve};
use serde_json::{Value, json};
use std::env;
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[cfg(has_cbc)]
mod cbc;

const CASES: [&str; 4] = [
    "knapsack_160",
    "knapsack_512",
    "knapsack_2048",
    "orders_2048",
];
const CBC: &str = "org.minizinc.mip.coin-bc";
const GECODE: &str = "org.gecode.gecode";
const OPTIMAL: &str = "OPTIMAL_SOLUTION";
const BUDGET: Duration = Duration::from_secs(10);
const SAMPLES: usize = 9;

struct Fixture {
    capacity: u32,
    rows: Vec<(u32, i64)>,
    orders: bool,
}

impl Fixture {
    fn load(name: &str) -> Self {
        fn varied(count: usize, mut state: u32) -> Vec<(u32, i64)> {
            let mut next = |limit| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (state >> 8) % limit
            };
            (0..count)
                .map(|_| (1 + next(255), 1 + i64::from(next(511))))
                .collect()
        }
        fn repeated(pattern: &[(u32, i64)]) -> Vec<(u32, i64)> {
            (0..2048)
                .map(|i| pattern[(13 * i + 2) % pattern.len()])
                .collect()
        }
        let (capacity, rows) = match name {
            "knapsack_160" => (1400, varied(160, 93621)),
            "knapsack_512" => (4500, varied(512, 88714)),
            "knapsack_2048" => (
                2000,
                repeated(&[
                    (2, 6),
                    (3, 7),
                    (4, 9),
                    (5, 12),
                    (6, 13),
                    (8, 18),
                    (11, 22),
                    (15, 29),
                ]),
            ),
            "orders_2048" => (
                1024,
                repeated(&[3, 5, 6, 9, 11, 13, 17, 19, 23, 29, 31].map(|weight| (weight, 1))),
            ),
            "tiny" => (1, vec![(1, 1)]),
            _ => panic!("unknown fixture {name}"),
        };
        Self {
            capacity,
            rows,
            orders: name == "orders_2048",
        }
    }

    fn families(&self) -> Vec<Vec<OptionScore>> {
        self.rows
            .iter()
            .map(|&(weight, value)| {
                vec![OptionScore {
                    weight,
                    score: if self.orders {
                        vec![1, i64::from(weight)]
                    } else {
                        vec![value]
                    },
                }]
            })
            .collect()
    }

    fn input(&self) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "capacity": self.capacity,
            "priorities": 1 + usize::from(self.orders),
            "families": self.families().iter().map(|family| {
                json!([{"weight": family[0].weight, "score": family[0].score}])
            }).collect::<Vec<_>>(),
        }))
        .unwrap()
    }

    fn oracle(&self) -> Vec<i64> {
        let mut best = vec![-1; self.capacity as usize + 1];
        best[0] = 0;
        for &(weight, value) in &self.rows {
            let weight = weight as usize;
            for used in (weight..best.len()).rev() {
                if best[used - weight] >= 0 {
                    best[used] = best[used].max(best[used - weight] + value);
                }
            }
        }
        let score = *best.iter().max().unwrap();
        if self.orders {
            vec![
                score,
                best.iter().rposition(|&value| value == score).unwrap() as i64,
            ]
        } else {
            vec![score]
        }
    }

    fn witness(&self, indices: impl IntoIterator<Item = usize>) -> (u32, Vec<i64>) {
        let mut previous = None;
        let mut count = 0;
        let mut load = 0;
        let mut value = 0;
        for index in indices {
            assert!(previous.is_none_or(|previous| index > previous));
            previous = Some(index);
            count += 1;
            load += self.rows[index].0;
            value += self.rows[index].1;
        }
        assert!(load <= self.capacity);
        let score = if self.orders {
            vec![count, i64::from(load)]
        } else {
            vec![value]
        };
        (load, score)
    }

    fn bound(&self) -> i64 {
        let mut rows = self.rows.clone();
        rows.sort_by(|&(w1, v1), &(w2, v2)| (v2 * i64::from(w1)).cmp(&(v1 * i64::from(w2))));
        let mut remaining = self.capacity;
        let mut bound = 0;
        for (weight, value) in rows {
            if weight > remaining {
                return bound + value * i64::from(remaining) / i64::from(weight);
            }
            remaining -= weight;
            bound += value;
        }
        bound
    }

    fn model(&self) -> Model {
        let weights: Vec<_> = self.rows.iter().map(|&(weight, _)| weight).collect();
        let values: Vec<_> = self.rows.iter().map(|&(_, value)| value).collect();
        let capacity = self.capacity;
        let mut base = format!(
            "set of int: I = 1..{};\narray[I] of var 0..1: x;\narray[I] of int: w = {weights:?};\nconstraint {LOAD} <= {capacity};\n",
            self.rows.len()
        );
        let (bound, expression) = if self.orders {
            (
                i64::from(capacity / weights.into_iter().min().unwrap()),
                COUNT,
            )
        } else {
            base.push_str(&format!("array[I] of int: v = {values:?};\n"));
            (self.bound(), "sum(i in I)(v[i]*x[i])")
        };
        let first = format!("{base}{}", objective(bound, expression));
        Model { base, first }
    }
}

const COUNT: &str = "sum(i in I)(x[i])";
const LOAD: &str = "sum(i in I)(w[i]*x[i])";

struct Model {
    base: String,
    first: String,
}

fn objective(bound: i64, expression: &str) -> String {
    format!(
        "var 0..{bound}: objective = {expression};\nsolve minimize -objective;\n{}",
        r#"
        output ["{\"x\":" ++ show(x) ++ ",\"objective\":" ++ show(objective) ++ "}"];
    "#
    )
}

fn ergodis_cli() -> Command {
    Command::new(env::var_os("ERGODIS_BIN").expect("set ERGODIS_BIN to the patched CLI"))
}

fn minizinc() -> Command {
    Command::new(env::var_os("MINIZINC_BIN").unwrap_or_else(|| "minizinc".into()))
}

fn execute(command: &mut Command, input: &[u8]) -> Vec<u8> {
    try_execute(command, input).unwrap_or_else(|error| panic!("{error}"))
}

fn try_execute(command: &mut Command, input: &[u8]) -> Result<Vec<u8>, String> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("could not launch {command:?}: {error}"))?;
    let write_result = child.stdin.take().unwrap().write_all(input);
    let output = child
        .wait_with_output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        let diagnostic = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "{command:?} exited with {}: {}",
            output.status,
            diagnostic.trim()
        ));
    }
    write_result.map_err(|error| error.to_string())?;
    Ok(output.stdout)
}

fn run_ergodis(input: &[u8], expected: &Value) -> Value {
    let output = execute(
        ergodis_cli().args(["capacity-select", "--input", "-"]),
        input,
    );
    let answer: Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(answer["status"], "optimal");
    assert_eq!(&answer["score"], expected);
    answer
}

fn verify_ergodis(fixture: &Fixture, answer: &Value) {
    let (load, score) =
        fixture.witness(answer["choices"].as_array().unwrap().iter().map(|choice| {
            assert_eq!(choice["option"], 0);
            choice["family"].as_u64().unwrap() as usize
        }));
    assert_eq!(answer["used_capacity"], load);
    assert_eq!(answer["score"], json!(score));
}

#[derive(Default)]
struct Stage {
    terminal: String,
    solution: Option<Value>,
    flatten_secs: Option<f64>,
    solve_secs: Option<f64>,
}

impl Stage {
    fn objective(&self) -> i64 {
        self.solution.as_ref().expect("missing solution")["objective"]
            .as_i64()
            .unwrap()
    }
}

fn run_stage(solver: &str, source: &str, remaining: Duration) -> Stage {
    try_run_stage(solver, source, remaining).unwrap_or_else(|error| panic!("{error}"))
}

fn try_run_stage(solver: &str, source: &str, remaining: Duration) -> Result<Stage, String> {
    let limit = remaining.as_millis().max(1).to_string();
    let output = try_execute(
        minizinc().args([
            "--solver",
            solver,
            "-p",
            "1",
            "--json-stream",
            "--statistics",
            "--no-intermediate-solutions",
            "--time-limit",
            &limit,
            "-",
        ]),
        source.as_bytes(),
    )?;
    let mut stage = Stage {
        terminal: "NO_STATUS".into(),
        ..Stage::default()
    };
    for frame in serde_json::Deserializer::from_slice(&output).into_iter::<Value>() {
        let frame = frame.map_err(|error| error.to_string())?;
        match frame["type"].as_str() {
            Some("solution") => {
                let payload = frame["output"]["default"]
                    .as_str()
                    .ok_or("missing solution payload")?;
                stage.solution =
                    Some(serde_json::from_str(payload).map_err(|error| error.to_string())?);
            }
            Some("status") => {
                stage.terminal = frame["status"].as_str().ok_or("missing status")?.into()
            }
            Some("statistics") => {
                stage.flatten_secs = frame["statistics"]["flatTime"]
                    .as_f64()
                    .or(stage.flatten_secs);
                stage.solve_secs = frame["statistics"]["solveTime"]
                    .as_f64()
                    .or(stage.solve_secs);
            }
            _ => {}
        }
    }
    Ok(stage)
}

fn run_mzn(fixture: &Fixture, model: &Model, solver: &str) -> Vec<Stage> {
    let start = Instant::now();
    let mut stages = vec![run_stage(solver, &model.first, BUDGET)];
    if fixture.orders && stages[0].terminal == OPTIMAL {
        let count = stages[0].objective();
        let second = format!(
            "{}constraint {COUNT} = {count};\n{}",
            model.base,
            objective(i64::from(fixture.capacity), LOAD)
        );
        if let Some(remaining) = BUDGET.checked_sub(start.elapsed()) {
            stages.push(run_stage(solver, &second, remaining));
        }
    }
    stages
}

fn verify_mzn(fixture: &Fixture, stages: &[Stage], expected: &[i64]) -> bool {
    for (priority, stage) in stages.iter().enumerate() {
        if let Some(solution) = &stage.solution {
            let decisions = solution["x"].as_array().unwrap();
            assert_eq!(decisions.len(), fixture.rows.len());
            let (_, score) =
                fixture.witness(decisions.iter().enumerate().filter_map(|(index, choice)| {
                    match choice.as_i64() {
                        Some(0) => None,
                        Some(1) => Some(index),
                        _ => panic!("non-binary MiniZinc decision"),
                    }
                }));
            assert_eq!(score[priority], stage.objective());
            if priority > 0 {
                assert_eq!(score[..priority], expected[..priority]);
            }
            if stage.terminal == OPTIMAL {
                assert_eq!(score[priority], expected[priority]);
            }
        } else {
            assert_ne!(
                stage.terminal, OPTIMAL,
                "optimal response omitted the witness"
            );
        }
    }
    stages.len() == expected.len() && stages.iter().all(|stage| stage.terminal == OPTIMAL)
}

fn proved(stages: &[Stage], expected: &[i64]) {
    assert_eq!(stages.len(), expected.len());
    for (stage, &score) in stages.iter().zip(expected) {
        assert_eq!(stage.terminal, OPTIMAL);
        assert_eq!(stage.objective(), score);
    }
}

#[divan::bench_group(sample_count = 9, sample_size = 1)]
mod libraries {
    use super::*;

    #[divan::bench(args = CASES)]
    fn ergodis_library(bencher: Bencher, name: &str) {
        let fixture = Fixture::load(name);
        let families = fixture.families();
        let run = || {
            solve(
                fixture.capacity,
                1 + usize::from(fixture.orders),
                black_box(&families),
                Limits::default(),
            )
            .unwrap()
        };
        let optimum = run();
        let (load, score) = fixture.witness(optimum.choices.iter().map(|choice| {
            assert_eq!(choice.option, 0);
            choice.family
        }));
        assert_eq!(optimum.used_capacity, load);
        assert_eq!(optimum.score, score);
        assert_eq!(score, fixture.oracle());
        bencher.bench_local(run);
    }

    #[cfg(has_cbc)]
    #[divan::bench(args = CASES)]
    fn cbc_library(bencher: Bencher, name: &str) {
        let fixture = Fixture::load(name);
        let expected = fixture.oracle();
        cbc::solve(&fixture, &expected);
        bencher.bench_local(|| cbc::solve(black_box(&fixture), &expected));
    }
}

#[divan::bench_group(sample_count = 9, sample_size = 1)]
mod process_workloads {
    use super::*;

    #[divan::bench(args = CASES)]
    fn ergodis_process(bencher: Bencher, name: &str) {
        let fixture = Fixture::load(name);
        let input = fixture.input();
        let expected = json!(fixture.oracle());
        verify_ergodis(&fixture, &run_ergodis(&input, &expected));
        bencher.bench_local(|| run_ergodis(&input, &expected));
    }

    #[divan::bench(args = CASES)]
    fn cbc_process(bencher: Bencher, name: &str) {
        let fixture = Fixture::load(name);
        let model = fixture.model();
        let expected = fixture.oracle();
        assert!(verify_mzn(
            &fixture,
            &run_mzn(&fixture, &model, CBC),
            &expected
        ));
        bencher.bench_local(|| {
            let stages = run_mzn(&fixture, &model, CBC);
            proved(&stages, &expected);
            stages
        });
    }
}

#[divan::bench_group(sample_count = 9, sample_size = 1)]
mod process_baselines {
    use super::*;

    #[divan::bench]
    fn ergodis_version(bencher: Bencher) {
        bencher.bench_local(|| execute(ergodis_cli().arg("--version"), b""));
    }

    #[divan::bench]
    fn minizinc_version(bencher: Bencher) {
        bencher.bench_local(|| execute(minizinc().arg("--version"), b""));
    }

    #[divan::bench]
    fn ergodis_tiny(bencher: Bencher) {
        let fixture = Fixture::load("tiny");
        let input = fixture.input();
        let expected = json!([1]);
        verify_ergodis(&fixture, &run_ergodis(&input, &expected));
        bencher.bench_local(|| run_ergodis(&input, &expected));
    }

    #[divan::bench]
    fn cbc_tiny(bencher: Bencher) {
        minizinc_tiny(bencher, CBC);
    }

    #[divan::bench]
    fn gecode_tiny(bencher: Bencher) {
        minizinc_tiny(bencher, GECODE);
    }

    fn minizinc_tiny(bencher: Bencher, solver: &str) {
        let fixture = Fixture::load("tiny");
        let model = fixture.model();
        assert!(verify_mzn(
            &fixture,
            &run_mzn(&fixture, &model, solver),
            &[1]
        ));
        bencher.bench_local(|| {
            let stages = run_mzn(&fixture, &model, solver);
            proved(&stages, &[1]);
            stages
        });
    }
}

fn median_ms(mut seconds: Vec<f64>) -> f64 {
    seconds.sort_by(f64::total_cmp);
    seconds[seconds.len() / 2] * 1000.0
}

fn diagnostics(cbc: bool, gecode: bool) {
    if !cbc && !gecode {
        return;
    }
    for name in CASES {
        let fixture = Fixture::load(name);
        let expected = fixture.oracle();
        let model = fixture.model();
        let mut flatten = Vec::new();
        let mut solve = Vec::new();
        if cbc {
            for trial in 0..=SAMPLES {
                let measured = run_mzn(&fixture, &model, CBC);
                assert!(verify_mzn(&fixture, &measured, &expected));
                if trial > 0 {
                    flatten.push(
                        measured
                            .iter()
                            .map(|stage| stage.flatten_secs.unwrap())
                            .sum(),
                    );
                    solve.push(measured.iter().map(|stage| stage.solve_secs.unwrap()).sum());
                }
            }
        }
        let gecode_result = gecode.then(|| {
            let start = Instant::now();
            let stages = run_mzn(&fixture, &model, GECODE);
            json!({
                "wall_ms": start.elapsed().as_secs_f64() * 1000.0,
                "optimal": verify_mzn(&fixture, &stages, &expected),
                "stages": stages.iter().map(|stage| json!({
                    "terminal": stage.terminal, "objective": stage.solution.as_ref().map(|_| stage.objective()),
                })).collect::<Vec<_>>(),
            })
        });
        println!(
            "{}",
            json!({
                "case": name, "expected": expected, "cbc_samples": if cbc { SAMPLES } else { 0 },
                "cbc_flatten_ms": cbc.then(|| median_ms(flatten)),
                "cbc_solver_reported_ms": cbc.then(|| median_ms(solve)),
                "gecode": gecode_result,
            })
        );
    }
}

fn optional(name: &str, probe: Result<(), String>) -> bool {
    match probe {
        Ok(()) => true,
        Err(error) => {
            eprintln!("Skipping {name}: {error}");
            false
        }
    }
}

fn check_backend(name: &str, solver: &str) -> bool {
    let model = Fixture::load("tiny").model();
    let result = try_run_stage(solver, &model.first, BUDGET).and_then(|stage| {
        if stage.terminal == OPTIMAL && stage.solution.as_ref().is_some_and(|x| x["objective"] == 1)
        {
            Ok(())
        } else {
            Err(format!(
                "the tiny probe did not prove its optimum (status {})",
                stage.terminal
            ))
        }
    });
    optional(name, result)
}

fn main() {
    let diagnose = env::args_os().any(|arg| arg == "--diagnostics");
    let libraries_only = env::var_os("CAPACITY_LIBRARIES_ONLY").is_some();
    if libraries_only {
        if diagnose {
            eprintln!("Skipping MiniZinc diagnostics in library-only mode");
        } else {
            announce_native_cbc();
            divan::Divan::from_args()
                .skip_regex("process_(workloads|baselines)")
                .run_benches();
        }
        return;
    }

    let minizinc_available = optional(
        "MiniZinc process benchmarks",
        try_execute(minizinc().arg("--version"), b"").map(|_| ()),
    );
    let cbc_process = minizinc_available && check_backend("MiniZinc/CBC process benchmarks", CBC);
    let gecode_process =
        minizinc_available && check_backend("MiniZinc/Gecode process benchmarks", GECODE);
    if diagnose {
        diagnostics(cbc_process, gecode_process);
        return;
    }

    announce_native_cbc();
    let mut divan = divan::Divan::from_args();
    let ergodis_probe = env::var_os("ERGODIS_BIN")
        .ok_or_else(|| "set ERGODIS_BIN to the patched CLI to enable these benchmarks".into())
        .and_then(|_| {
            try_execute(ergodis_cli().args(["capacity-select", "--help"]), b"").map(|_| ())
        });
    if !optional("Ergodis process benchmarks", ergodis_probe) {
        divan = divan.skip_regex("ergodis_(process|version|tiny)");
    }
    if !minizinc_available {
        divan = divan.skip_regex("minizinc_version");
    }
    if !cbc_process {
        divan = divan.skip_regex("cbc_(process|tiny)");
    }
    if !gecode_process {
        divan = divan.skip_regex("gecode_tiny");
    }
    divan.run_benches();
}

fn announce_native_cbc() {
    #[cfg(has_cbc)]
    eprintln!("Direct CBC library {}", cbc::version());
    #[cfg(not(has_cbc))]
    eprintln!("Skipping direct CBC: a usable CBC development library was not found by pkg-config");
}
