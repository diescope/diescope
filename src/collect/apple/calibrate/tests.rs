use super::*;
use crate::fixtures::front_value;
use serde_json::json;

const STEP: &str = include_str!("../../../testdata/m4max_step_report_front.md");
const STEP_LOAD: &str = include_str!("../../../testdata/m4max_step_load.txt");
const STEP_SAMPLES: &str = include_str!("../../../testdata/m4max_step_samples.csv");
const STEP_COUNTERS: &str = include_str!("../../../testdata/m4max_step_counters.csv");
const STEP_GPU_UTIL: &str = include_str!("../../../testdata/m4max_step_gpu_util.csv");

/// The `report.json` the old step recording's front matter stands for, with the fields
/// the check reads, each from the front matter's own value. The front matter has the start
/// in ms; the report's nanosecond field is that start, synthesized.
fn report_of(front: &str) -> String {
    let ms = front_value(front, "t_start_unix_ms")
        .parse::<u64>()
        .unwrap();
    json!({
        "t_start_unix_ns": ms * 1_000_000,
        "gpu": {
            "name": front_value(front, "gpu"),
            "driver": front_value(front, "driver"),
            "chip": front_value(front, "chip"),
            "unit_table": front_value(front, "unit_table"),
        },
        "results": {
            "units": [{
                "key": "fp32",
                "name": "FP32",
                "recipe": {"metric": "F32 Utilization"},
            }],
        },
    })
    .to_string()
}

/// A calibrate run folder recorded on the M4 Max on 2026-11-19, copied unchanged.
macro_rules! live {
    ($case:literal) => {
        RunText {
            load: include_str!(concat!(
                "../../../testdata/m4max_cal_",
                $case,
                "/stdout.txt"
            ))
            .into(),
            report: include_str!(concat!(
                "../../../testdata/m4max_cal_",
                $case,
                "/report.json"
            ))
            .into(),
            samples: include_str!(concat!(
                "../../../testdata/m4max_cal_",
                $case,
                "/samples.csv"
            ))
            .into(),
            counters: include_str!(concat!(
                "../../../testdata/m4max_cal_",
                $case,
                "/counters.csv"
            ))
            .into(),
            gpu_util: include_str!(concat!(
                "../../../testdata/m4max_cal_",
                $case,
                "/gpu_util.csv"
            ))
            .into(),
        }
    };
}

fn recorded_full() -> RunText {
    live!("full")
}

fn recorded_half() -> RunText {
    live!("half")
}

fn recorded_live_step() -> RunText {
    live!("step")
}

/// F32 rows of a report's counters.csv for the bins `from` to `to` s (run seconds) kept, with
/// a left-out bin before and after, as a run leaves them.
fn kept_counters(from: f64, to: f64) -> String {
    let mut csv = String::from(
        "t_start_s,t_end_s,counter_id,counter_name,samples,incomplete_samples,mean,kept,reason,rows\n",
    );
    let n = ((to - from) / 0.1).round() as i64;
    for i in -1..=n {
        let t = from + i as f64 * 0.1;
        let (kept, reason) = if (0..n).contains(&i) {
            ("true", "")
        } else {
            ("false", "outside_run")
        };
        writeln!(
            csv,
            "{t:.3},{:.3},14,F32 Utilization,4819,0,89,{kept},{reason},4819",
            t + 0.1
        )
        .unwrap();
    }
    csv
}

/// `run`'s report with `change` applied to it.
fn edited(run: &mut RunText, change: impl FnOnce(&mut Value)) {
    let mut report: Value = serde_json::from_str(&run.report).unwrap();
    change(&mut report);
    run.report = report.to_string();
}

/// The full run's start on the wall clock, s, from the recorded report.
const T0: f64 = 1_795_096_342.885_042;

/// A step run on the recorded full run's report: the load started 0.04 s in and stepped
/// `step` s into the run. Counter bins from 4.1 s to 13.3 s read `idle_fp32` before `edge`
/// and 84% from it on. IOReport's intervals (0.1 s each) show the GPU powered `idle_powered`%
/// before `edge` and 100% after, with the first one, the load's warm-up, at 12%.
fn step_run(step: f64, edge: f64, idle_fp32: f64, idle_powered: f64) -> RunText {
    let mut csv = String::from("t_start_s,t_end_s,die_util_pct,fp32_pct,gpu_powered_pct\n");
    for i in 0..92 {
        let t = 4.1 + f64::from(i) * 0.1;
        let pct = if t + 1e-6 < edge { idle_fp32 } else { 84.0 };
        let powered = if t + 1e-6 < edge { idle_powered } else { 100.0 };
        writeln!(csv, "{t:.3},{:.3},{pct},{pct},{powered}", t + 0.1).unwrap();
    }
    let mut counters = String::from(
        "t_start_s,t_end_s,counter_id,counter_name,samples,incomplete_samples,mean,kept,reason\n",
    );
    for i in 0..92 {
        let t = 4.1 + f64::from(i) * 0.1;
        let n = if t + 1e-6 < edge { 30 } else { 4819 };
        let line = format!("{t:.3},{:.3},14,F32 Utilization,{n},0,1,true,", t + 0.1);
        writeln!(counters, "{line}").unwrap();
    }
    let mut util = String::from("t_start_s,t_end_s,gpu_util_pct,source\n");
    for i in 0..133 {
        let start = f64::from(i) * 0.1;
        let powered = match (i, start + 1e-6 < edge) {
            (0, _) => 12.0,
            (_, true) => idle_powered,
            _ => 100.0,
        };
        let line = format!("{start:.3},{:.3},{powered},ioreport-gpuph", start + 0.1);
        writeln!(util, "{line}").unwrap();
    }
    RunText {
        load: format!(
            "start_epoch={:.3}\nstep_epoch={:.6}\nmode=step dispatches=1\n",
            T0 + 0.04,
            T0 + step
        ),
        report: recorded_full().report,
        samples: csv,
        counters,
        gpu_util: util,
    }
}

#[test]
fn the_kept_bins_are_read_from_counters_csv_not_the_notes() {
    let facts = read_report(&recorded_full(), true).unwrap();
    assert_eq!(facts.cores, 40.0);
    // full/counters.csv F32 rows: 99 kept, 10 outside the run, 1 partial.
    assert_eq!(facts.kept.len(), 1, "{:?}", facts.kept);
    assert!((facts.kept[0].0 - 4.822).abs() < 1e-3, "{:?}", facts.kept);
    assert!((facts.kept[0].1 - 14.722).abs() < 1e-3, "{:?}", facts.kept);
    assert!((facts.t_start_unix_s - T0).abs() < 1e-3);
    let mut none = recorded_full();
    none.counters = kept_counters(4.1, 4.1);
    assert!(read_report(&none, true).unwrap_err().contains("kept bins"));
    none.counters = String::new();
    assert!(read_report(&none, true).is_err());
}

#[test]
fn a_report_without_its_start_is_missing_input_named_for_both_checks() {
    let mut run = recorded_full();
    edited(&mut run, |r| r["t_start_unix_ns"] = Value::Null);
    assert!(read_report(&run, true)
        .unwrap_err()
        .contains("t_start_unix_ns"));
    assert_eq!(judge_full(&run).result, Outcome::CannotCheck);
    let mut step = step_run(6.0, 6.0, 0.01, 0.5);
    edited(&mut step, |r| r["t_start_unix_ns"] = Value::Null);
    let [edge, idle] = judge_step(&step);
    assert!(edge.detail.contains("t_start_unix_ns"), "{}", edge.detail);
    assert_eq!(idle.result, Outcome::CannotCheck);
}

#[test]
fn the_loads_seconds_are_placed_on_the_runs_clock_through_its_start() {
    let mut run = recorded_full();
    let rates: String = (0..=15)
        .map(|k| {
            let t = if (3..=11).contains(&k) { 14.3 } else { 1.0 };
            format!("second={k} tflops={t}\n")
        })
        .collect();
    run.load = format!("start_epoch={:.3}\n{rates}mode=fma\n", T0 + 2.0);
    let v = judge_full(&run);
    assert_eq!(v.result, Outcome::Pass, "{}", v.detail);
    assert!(v.detail.contains("load seconds 3 to 11"), "{}", v.detail);
    run.load = run.load.replace("start_epoch=", "other=");
    let v = judge_full(&run);
    assert!(v.detail.contains("no finite start_epoch"), "{}", v.detail);
}

#[test]
fn clocks_outside_the_judged_seconds_do_not_move_the_verdict() {
    let judged = judge_full(&recorded_full());
    let mut run = recorded_full();
    run.gpu_util = (run.gpu_util.lines())
        .map(|l| {
            let cells: Vec<&str> = l.split(',').collect();
            match cells[1].parse::<f64>() {
                Ok(end) if end <= 4.0 && !cells[4].is_empty() => {
                    format!(
                        "{},{},{},{},1400,{}",
                        cells[0],
                        cells[1],
                        cells[2],
                        cells[3],
                        cells[5..].join(",")
                    )
                }
                _ => l.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let moved = judge_full(&run);
    assert_eq!(moved.result, Outcome::Pass, "{}", moved.detail);
    assert_eq!(moved.numbers["clock_mhz"], judged.numbers["clock_mhz"]);
    assert_eq!(
        moved.numbers["expected_pct"],
        judged.numbers["expected_pct"]
    );
}

#[test]
fn the_clock_is_weighed_by_powered_ticks_inside_the_judged_seconds() {
    let util = "t_start_s,t_end_s,gpu_util_pct,source,gpu_clock_mhz,gpu_powered_ticks\n\
                0,1,100,x,1000,300\n1,2,100,x,2000,100\n2,3,100,x,3000,100\n3,4,,,5000,\n";
    let intervals = parse_intervals(util).unwrap();
    let mhz = judged_clock(&intervals, &[(0.0, 2.0)]).unwrap();
    assert!((mhz - 1250.0).abs() < 1e-9, "{mhz}");
    let half = judged_clock(&intervals, &[(0.5, 1.5)]).unwrap();
    assert!(
        (half - (1000.0 * 150.0 + 2000.0 * 50.0) / 200.0).abs() < 1e-9,
        "{half}"
    );
    assert!(judged_clock(&intervals, &[(5.0, 6.0)]).is_err());
}

#[test]
fn kept_bins_that_are_not_contiguous_leave_the_seconds_between_uncounted() {
    let mut csv = kept_counters(4.1, 8.0);
    for l in kept_counters(9.0, 13.3).lines().skip(1) {
        csv.push_str(l);
        csv.push('\n');
        csv.push_str(&l.replace("14,F32", "15,F16"));
        csv.push('\n');
    }
    let kept = kept_intervals(&csv).unwrap();
    let far = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6;
    assert!(
        kept.len() == 2 && far(kept[0], (4.1, 8.0)) && far(kept[1], (9.0, 13.3)),
        "{kept:?}"
    );
}

/// `samples.csv` with `fp32_pct` set to `to(bin middle)`.
fn samples_reading(csv: &str, to: impl Fn(f64) -> Option<f64>) -> String {
    (csv.lines())
        .map(|l| {
            let mut cells: Vec<String> = l.split(',').map(String::from).collect();
            let times = (cells[0].parse::<f64>(), cells[1].parse::<f64>());
            if let (Ok(a), Ok(b)) = times {
                if let Some(v) = to((a + b) / 2.0) {
                    cells[3] = v.to_string();
                }
            }
            cells.join(",")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The recorded full run with every sample reading `fp32`.
fn reading(fp32: f64) -> RunText {
    let mut run = recorded_full();
    run.samples = samples_reading(&run.samples, |_| Some(fp32));
    run
}

#[test]
fn bins_outside_the_judged_seconds_do_not_move_the_reading() {
    let judged = judge_full(&recorded_full());
    let mut run = recorded_full();
    run.samples = samples_reading(&run.samples, |mid| (mid < 5.0 || mid > 14.5).then_some(0.0));
    let v = judge_full(&run);
    assert_eq!(v.result, Outcome::Pass, "{}", v.detail);
    assert_eq!(v.numbers["read_pct"], judged.numbers["read_pct"]);
    run.samples = "t_start_s,t_end_s,fp32_pct,gpu_powered_pct\n".into();
    assert!(judge_full(&run)
        .detail
        .contains("no bin inside the judged seconds"));
}

#[test]
fn full_duty_passes_on_the_recorded_run() {
    let v = judge_full(&recorded_full());
    assert_eq!(v.result, Outcome::Pass, "{}", v.detail);
    assert!(
        (v.numbers["read_pct"] - 89.36).abs() < 0.005,
        "{}",
        v.detail
    );
    assert!((v.numbers["expected_pct"] - 89.28).abs() < 0.005);
    assert!((v.numbers["diff_points"] - 0.08).abs() < 0.005);
    assert!((v.numbers["bound_points"] - 4.46).abs() < 0.005);
    assert!(v.detail.contains("the bound is"), "{}", v.detail);
}

#[test]
fn full_duty_fails_when_fp32_is_off() {
    let v = judge_full(&reading(70.2));
    assert_eq!(v.result, Outcome::Fail, "{}", v.detail);
    assert!(v.numbers["diff_points"] < -10.0);
}

#[test]
fn full_duty_cannot_be_checked_without_three_seconds_or_a_number() {
    let mut run = recorded_full();
    run.load = format!(
        "start_epoch={:.3}\nsecond=5 tflops=13.5\nsecond=6 tflops=13.5\n",
        T0 + 0.04
    );
    let v = judge_full(&run);
    assert_eq!(v.result, Outcome::CannotCheck);
    assert!(v.detail.contains("2 whole seconds"), "{}", v.detail);
    let mut run = recorded_full();
    run.gpu_util = run.gpu_util.replace("gpu_clock_mhz", "other");
    let v = judge_full(&run);
    assert_eq!(v.result, Outcome::CannotCheck);
    assert!(v.detail.contains("clocked interval"), "{}", v.detail);
}

#[test]
fn half_duty_is_reported_and_never_gates() {
    let v = judge_half(&recorded_full());
    assert_eq!(v.result, Outcome::Reported, "{}", v.detail);
    assert!(!v.gated && v.measured.is_some());
    assert_eq!(exit_status(&[v]), 0);
}

#[test]
fn a_half_run_with_no_covered_whole_second_is_reported_absent() {
    let v = judge_half(&recorded_half());
    assert_eq!(v.result, Outcome::Reported, "{}", v.detail);
    assert!(!v.gated && v.measured.is_none());
    assert_eq!(
        v.detail,
        "no reading: 0 whole seconds of the load covered by kept bins, 3 needed"
    );
    assert_eq!(exit_status(&[v]), 0);
}

#[test]
fn the_printout_says_why_half_duty_has_no_reading() {
    let text = render(&[judge_full(&recorded_full()), judge_half(&recorded_half())]);
    let line = "half_duty: no reading: 0 whole seconds of the load covered by kept bins, 3 needed";
    assert!(text.contains(line), "{text}");
    assert!(text.contains("half_duty  reported"), "{text}");
    assert!(!text.contains("can't check"), "{text}");
}

#[test]
fn a_half_run_needs_its_start_and_its_seconds_before_it_is_reported_absent() {
    let seconds_only = |run: &RunText| {
        (run.load.lines())
            .filter(|l| l.starts_with("second="))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let mut run = recorded_half();
    run.load = seconds_only(&run);
    let v = judge_half(&run);
    assert_eq!(v.result, Outcome::CannotCheck, "{}", v.detail);
    assert!(v.detail.contains("start_epoch"), "{}", v.detail);
    run.load = format!("start_epoch=inf\n{}", seconds_only(&run));
    let v = judge_half(&run);
    assert_eq!(v.result, Outcome::CannotCheck, "{}", v.detail);
    assert!(v.detail.contains("finite start_epoch"), "{}", v.detail);
    run.load = "start_epoch=1795096549.039\nmode=fma\n".into();
    let v = judge_half(&run);
    assert_eq!(v.result, Outcome::CannotCheck, "{}", v.detail);
    assert!(v.detail.contains("no second= lines"), "{}", v.detail);
}

fn all_excluded(run: &mut RunText) {
    run.counters = (run.counters.lines())
        .map(|l| l.replace(",true,", ",false,outside_run,"))
        .collect::<Vec<_>>()
        .join("\n");
}

#[test]
fn a_half_run_with_every_bin_excluded_is_reported_absent() {
    let mut run = recorded_half();
    all_excluded(&mut run);
    let v = judge_half(&run);
    assert_eq!(v.result, Outcome::Reported, "{}", v.detail);
    assert!(
        v.detail.starts_with("no reading: 0 whole seconds"),
        "{}",
        v.detail
    );
    let mut full = recorded_full();
    all_excluded(&mut full);
    assert_eq!(judge_full(&full).result, Outcome::CannotCheck);
    run.counters = String::new();
    assert_eq!(judge_half(&run).result, Outcome::CannotCheck);
}

#[test]
fn a_whole_check_with_every_half_bin_excluded_exits_0_with_a_record() {
    let measure = |case: Case, l: &Path, o: &Path| {
        let mut run = recorded_case(case, l, o)?;
        if case == Case::Half {
            all_excluded(&mut run);
        }
        Ok(run)
    };
    let (f, _) = checked("halfexcluded", &fake_swiftc(true), &measure);
    let Ok(done) = f else {
        panic!("the check ended without verdicts")
    };
    assert_eq!(exit_status(&done.verdicts), 0);
    assert_eq!(done.verdicts[3].result, Outcome::Reported);
}

#[test]
fn a_half_run_that_cannot_be_read_is_still_cannot_check() {
    let mut run = recorded_half();
    run.gpu_util = String::new();
    assert_eq!(judge_half(&run).result, Outcome::CannotCheck);
    let mut run = recorded_half();
    run.load = String::new();
    assert_eq!(judge_half(&run).result, Outcome::CannotCheck);
}

#[test]
fn the_full_run_with_too_few_seconds_is_still_cannot_check() {
    let mut run = recorded_full();
    run.counters = kept_counters(4.1, 6.5);
    let v = judge_full(&run);
    assert_eq!(v.result, Outcome::CannotCheck, "{}", v.detail);
    assert_eq!(exit_status(&[v]), 2);
}

#[test]
fn the_recorded_step_run_reads_its_edge_and_idle() {
    let [edge, idle] = judge_step(&recorded_live_step());
    assert_eq!(edge.result, Outcome::Pass, "{}", edge.detail);
    assert!(
        (edge.numbers["off_s"] + 0.021).abs() < 0.0005,
        "{}",
        edge.detail
    );
    assert_eq!(idle.result, Outcome::Pass, "{}", idle.detail);
    assert!(
        (idle.numbers["max_powered_pct"] - 0.40).abs() < 0.005,
        "{}",
        idle.detail
    );
    assert!(!idle.numbers.contains_key("max_counter_powered_pct"));
}

#[test]
fn a_clean_step_passes_both() {
    let [edge, idle] = judge_step(&step_run(6.02, 6.0, 0.01, 0.5));
    assert_eq!(edge.result, Outcome::Pass, "{}", edge.detail);
    assert_eq!(idle.result, Outcome::Pass, "{}", idle.detail);
    assert_eq!(idle.numbers["intervals"], 59.0);
}

#[test]
fn the_edge_is_one_bin_either_way() {
    let edge = |step: f64| judge_step(&step_run(step, 6.0, 0.01, 0.5))[0].clone();
    assert_eq!(edge(5.9).result, Outcome::Pass);
    assert_eq!(edge(5.8).result, Outcome::Fail);
    let early = edge(6.2);
    assert_eq!(early.result, Outcome::Fail, "{}", early.detail);
    assert!(early.detail.contains("Bound: 0.1 s."), "{}", early.detail);
}

#[test]
fn a_noisy_or_powered_idle_fails() {
    let [edge, idle] = judge_step(&step_run(6.0, 6.0, 5.0, 0.5));
    assert_eq!(edge.result, Outcome::Pass);
    assert_eq!(idle.result, Outcome::Fail, "{}", idle.detail);
    let [_, idle] = judge_step(&step_run(6.0, 6.0, 0.01, 100.0));
    assert_eq!(idle.result, Outcome::Fail, "{}", idle.detail);
    assert!(idle.detail.contains("at most 100.00%"), "{}", idle.detail);
    let powered = |p: f64| judge_step(&step_run(6.0, 6.0, 0.01, p))[1].result;
    assert_eq!(powered(5.1), Outcome::Fail);
    assert_eq!(powered(4.9), Outcome::Pass);
}

#[test]
fn a_counter_bin_powered_all_through_is_not_idle() {
    let mut run = step_run(6.0, 6.0, 0.01, 0.5);
    run.samples = (run.samples.lines())
        .map(|l| match l.starts_with("5.0") {
            true => l.replace(",0.5", ",100"),
            false => l.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n");
    let [edge, idle] = judge_step(&run);
    assert_eq!(edge.result, Outcome::Pass, "{}", edge.detail);
    assert_eq!(idle.result, Outcome::Fail, "{}", idle.detail);
    assert!(idle.detail.contains("powered 100%"), "{}", idle.detail);
}

#[test]
fn one_powered_interval_among_idle_ones_fails() {
    let mut run = step_run(6.0, 6.0, 0.01, 0.5);
    let mut lines: Vec<String> = run.gpu_util.lines().map(String::from).collect();
    lines[30] = lines[30].replace(",0.5,", ",60,");
    run.gpu_util = lines.join("\n");
    let [_, idle] = judge_step(&run);
    assert_eq!(idle.result, Outcome::Fail, "{}", idle.detail);
    assert_eq!(idle.numbers["max_powered_pct"], 60.0);
}

#[test]
fn the_loads_warm_up_is_not_idle() {
    let [_, idle] = judge_step(&step_run(6.0, 6.0, 0.01, 0.5));
    assert_eq!(idle.result, Outcome::Pass, "{}", idle.detail);
    assert_eq!(idle.numbers["max_powered_pct"], 0.5);
}

/// `run`'s samples.csv without the bins before 6 s, as a capture that began late leaves it.
fn without_idle_bins(run: &mut RunText) {
    run.samples = (run.samples.lines())
        .filter(|l| !l.starts_with("4.") && !l.starts_with("5.") || l.starts_with("t_"))
        .collect::<Vec<_>>()
        .join("\n");
}

#[test]
fn idle_needs_a_second_of_intervals_not_a_bin_count() {
    let [_, idle] = judge_step(&step_run(0.9, 0.9, 0.01, 0.5));
    assert_eq!(idle.result, Outcome::CannotCheck, "{}", idle.detail);
    assert!(idle.detail.contains("1 s needed"), "{}", idle.detail);
}

#[test]
fn without_counter_bins_before_the_step_idle_is_checked_on_ioreport_alone() {
    let mut run = step_run(6.0, 6.0, 0.01, 0.5);
    without_idle_bins(&mut run);
    let [_, idle] = judge_step(&run);
    assert_eq!(idle.result, Outcome::Pass, "{}", idle.detail);
    assert_eq!(idle.numbers["counter_bins"], 0.0);
    assert!(idle.detail.contains("IOReport only"), "{}", idle.detail);
    let json = serde_json::to_value(&idle).unwrap();
    for key in ["max_fp32_pct", "max_counter_powered_pct"] {
        assert!(json["numbers"].get(key).is_none(), "{key}: {json}");
    }
    for field in ["expected", "difference"] {
        assert!(json.get(field).is_none(), "{field}: {json}");
    }
    assert!(json["numbers"]["max_powered_pct"].is_f64(), "{json}");
    let text = render(&[idle]);
    assert!(!text.contains("Maximum idle-bin"), "{text}");
    assert!(!text.contains("unavailable"), "{text}");
}

#[test]
fn the_recorded_m4_max_step_passes_and_sets_the_idle_bounds() {
    let run = RunText {
        load: STEP_LOAD.into(),
        report: report_of(STEP),
        samples: STEP_SAMPLES.into(),
        counters: STEP_COUNTERS.into(),
        gpu_util: STEP_GPU_UTIL.into(),
    };
    let [edge, idle] = judge_step(&run);
    assert_eq!(edge.result, Outcome::Pass, "{}", edge.detail);
    assert!(
        (edge.numbers["off_s"] + 0.019).abs() < 0.002,
        "{}",
        edge.detail
    );
    assert_eq!(idle.result, Outcome::Pass, "{}", idle.detail);
    assert!((idle.numbers["max_powered_pct"] - 2.501).abs() < 0.001);
    assert!((idle.numbers["max_fp32_pct"] - 0.0033).abs() < 0.0001);
    assert!(idle.numbers["seconds"] > 5.0);
    assert!(idle.detail.contains("no counter bin may be powered 100%"));
    assert!((idle.numbers["max_counter_powered_pct"] - 6.2645).abs() < 0.001);
    let line = "Maximum idle-bin gpu_powered_pct: 6.26%. Bound: under 100%.";
    assert!(idle.detail.contains(line));
    assert!(render(&[idle]).contains(line));
}

#[test]
fn mostly_powered_bins_fail_and_report_their_maximum() {
    let mut run = step_run(6.0, 6.0, 0.01, 0.5);
    let mut n = 0;
    run.samples = (run.samples.lines())
        .map(|l| {
            let first = l.split(',').next().unwrap_or("");
            if !first.parse::<f64>().is_ok_and(|t| t < 5.9) {
                return l.to_string();
            }
            n += 1;
            let (head, _) = l.rsplit_once(',').unwrap();
            format!("{head},{}", if n <= 17 { "100" } else { "55" })
        })
        .collect::<Vec<_>>()
        .join("\n");
    let [_, idle] = judge_step(&run);
    assert_eq!(idle.result, Outcome::Fail, "{}", idle.detail);
    assert_eq!(idle.numbers["max_counter_powered_pct"], 100.0);
    assert_eq!(idle.numbers["max_powered_pct"], 0.5);
}

#[test]
fn a_non_finite_number_in_the_step_inputs_cannot_pass() {
    for (in_samples, col, bad) in [
        (true, 3, "NaN"),
        (true, 3, "inf"),
        (true, 4, "NaN"),
        (false, 2, "NaN"),
        (false, 2, "-inf"),
    ] {
        let mut run = step_run(6.0, 6.0, 0.01, 0.5);
        let target = if in_samples {
            &mut run.samples
        } else {
            &mut run.gpu_util
        };
        let mut lines: Vec<String> = target.lines().map(String::from).collect();
        let mut cells: Vec<String> = lines[5].split(',').map(String::from).collect();
        cells[col] = bad.into();
        lines[5] = cells.join(",");
        *target = lines.join("\n");
        let [edge, idle] = judge_step(&run);
        assert_eq!(idle.result, Outcome::CannotCheck, "{}", idle.detail);
        assert_eq!(edge.result, Outcome::CannotCheck, "{}", edge.detail);
        assert!(
            idle.detail.contains("not a finite number"),
            "{}",
            idle.detail
        );
        assert_eq!(exit_status(&[edge, idle]), 2, "{bad} in column {col}");
    }
}

/// `gpu_util.csv` with every clocked interval at `mhz`.
fn with_clock(csv: &str, mhz: &str) -> String {
    (csv.lines())
        .map(|l| {
            let mut cells: Vec<&str> = l.split(',').collect();
            if cells[0].parse::<f64>().is_ok() && !cells[4].is_empty() {
                cells[4] = mhz;
            }
            cells.join(",")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn unusable_report_numbers_cannot_be_checked() {
    let cases: [(&str, Value); 2] = [
        ("/gpu/name", json!("Apple M4 Max (0-core GPU)")),
        ("/gpu/name", json!("Apple M4 Max")),
    ];
    for (pointer, bad) in cases {
        let mut run = recorded_full();
        edited(&mut run, |r| *r.pointer_mut(pointer).unwrap() = bad.clone());
        let v = judge_full(&run);
        assert_eq!(
            v.result,
            Outcome::CannotCheck,
            "{pointer} {bad}: {}",
            v.detail
        );
        assert_eq!(exit_status(&[v]), 2);
    }
    for clock in ["0", "-5"] {
        let mut run = recorded_full();
        run.gpu_util = with_clock(&run.gpu_util, clock);
        assert_eq!(judge_full(&run).result, Outcome::CannotCheck, "{clock}");
    }
    let mut run = recorded_full();
    run.load = (5..9).map(|k| format!("second={k} tflops=inf\n")).collect();
    assert_eq!(judge_full(&run).result, Outcome::CannotCheck);
}

#[test]
fn derived_numbers_that_are_not_finite_cannot_be_checked() {
    let mut run = recorded_full();
    run.gpu_util = with_clock(&run.gpu_util, "1e-320");
    let v = judge_full(&run);
    assert_eq!(v.result, Outcome::CannotCheck, "{}", v.detail);
    assert!(v.detail.contains("isn't finite"), "{}", v.detail);
}

#[test]
fn one_non_finite_load_second_among_valid_ones_cannot_be_checked() {
    let mut run = recorded_full();
    run.load = (run.load.lines())
        .map(|l| {
            if l.starts_with("second=6 ") {
                "second=6 tflops=NaN"
            } else {
                l
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let v = judge_full(&run);
    assert_eq!(v.result, Outcome::CannotCheck, "{}", v.detail);
    assert!(v.detail.contains("non-finite"), "{}", v.detail);
}

#[test]
fn the_table_names_its_columns_and_carries_the_notes() {
    let text = render(&[judge_full(&reading(70.2)), judge_half(&recorded_half())]);
    let first = text.lines().next().unwrap();
    for c in [
        "Check",
        "Result",
        "Measured",
        "Expected",
        "Difference",
        "Bound",
    ] {
        assert!(first.contains(c), "{first}");
    }
    assert!(text.contains("70.20%") && text.contains("fail"), "{text}");
    assert!(!text.contains("not measured") && !text.contains("not established"));
    assert!(!text.contains("84%"), "{text}");
}

#[test]
fn a_step_outside_the_window_cannot_be_checked() {
    let [edge, _] = judge_step(&step_run(2.0, 0.0, 0.01, 0.5));
    assert_eq!(edge.result, Outcome::CannotCheck, "{}", edge.detail);
    let [edge, _] = judge_step(&step_run(12.9, 12.9, 0.01, 0.5));
    assert_eq!(edge.result, Outcome::CannotCheck);
    let mut run = step_run(6.0, 6.0, 0.01, 0.5);
    run.load = "mode=step\n".into();
    assert!(judge_step(&run)[0].detail.contains("no step_epoch"));
}

#[test]
fn the_exit_status_ranks_fail_over_cannot_over_pass() {
    let v = |result, gated| {
        Verdict {
            gated,
            ..Verdict::cannot("x", gated, "")
        }
        .with(result)
    };
    let status = |a: &[Verdict]| exit_status(a);
    assert_eq!(
        status(&[v(Outcome::Pass, true), v(Outcome::Reported, false)]),
        0
    );
    assert_eq!(
        status(&[v(Outcome::Pass, true), v(Outcome::CannotCheck, true)]),
        2
    );
    assert_eq!(
        status(&[v(Outcome::CannotCheck, true), v(Outcome::Fail, true)]),
        1
    );
    assert_eq!(
        status(&[v(Outcome::Pass, true), v(Outcome::CannotCheck, false)]),
        0
    );
}

impl Verdict {
    fn with(mut self, result: Outcome) -> Self {
        self.result = result;
        self
    }
}

#[test]
fn the_edge_reads_rows_so_the_window_rule_cannot_move_it() {
    let skipped = ["4.546536", "5.446536", "5.546536"];
    let kept: String = (STEP_SAMPLES.lines())
        .filter(|l| !skipped.iter().any(|s| l.starts_with(s)))
        .map(|l| format!("{l}\n"))
        .collect();
    let counters = STEP_COUNTERS.replace(
        "5.546536,5.646536,14,F32 Utilization,3602,0,89.37365920194812,true,",
        "5.546536,5.646536,14,F32 Utilization,3602,0,89.37365920194812,false,partial_rows",
    );
    assert!(counters.contains("false,partial_rows"));
    let run = RunText {
        load: STEP_LOAD.into(),
        report: report_of(STEP),
        samples: kept,
        counters,
        gpu_util: STEP_GPU_UTIL.into(),
    };
    let [edge, _] = judge_step(&run);
    assert_eq!(edge.result, Outcome::Pass, "{}", edge.detail);
    assert_eq!(edge.numbers["edge_bin_start_s"], 5.546536);
    assert_eq!(edge.numbers["level_samples"], 4819.0);
}

#[test]
fn a_counters_csv_without_f32_rows_cannot_judge_the_edge() {
    let mut run = step_run(6.0, 6.0, 0.01, 0.5);
    run.counters = run.counters.replace("F32 Utilization", "F16 Utilization");
    let [edge, idle] = judge_step(&run);
    assert_eq!(edge.result, Outcome::CannotCheck, "{}", edge.detail);
    assert_eq!(idle.result, Outcome::Pass, "{}", idle.detail);
}

fn scratch(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "diescope-calibrate-test-{}-{name}-{}",
        std::process::id(),
        crate::time::now_ns()
    ));
    std::fs::create_dir_all(&p).unwrap();
    p
}

/// A stand-in swiftc: `--version` answers, and a compile writes `-o`'s file, or fails. Both
/// scripts are written once, before any test runs one: a script written while another test
/// forks can't be executed ("text file busy").
fn fake_swiftc(compile_ok: bool) -> String {
    use std::os::unix::fs::PermissionsExt;
    static SCRIPTS: std::sync::OnceLock<[String; 2]> = std::sync::OnceLock::new();
    let paths = SCRIPTS.get_or_init(|| {
        let dir = scratch("fake-swiftc");
        let bad = "echo 'error: no such module Metal' >&2; exit 1";
        [("bad", bad), ("ok", "touch \"$3\"")].map(|(name, compile)| {
            let path = dir.join(name);
            let head =
                "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'fake swiftc 1.0'; exit 0; fi\n";
            std::fs::write(&path, format!("{head}{compile}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path.display().to_string()
        })
    });
    paths[usize::from(compile_ok)].clone()
}

/// The recorded 1 GiB copy capture as a run of today's build leaves it: the report gains
/// the start (the capture's own, exact), the unit table and the memory unit, and
/// samples.csv holds the production analysis's reading of that unit, none of which the
/// recording's build wrote. The load's rates are scaled by `wall` and the counter's
/// readings by `counter`, so one recording stands for two loads.
fn copy_run(wall: f64, counter: f64) -> RunText {
    let cap = crate::fixtures::m4max_copy();
    let (layout, found) = cap.analysis("Apple M4 Max", Some(40));
    let mut report = cap.report.clone();
    report["t_start_unix_ns"] = json!(cap.t_start());
    report["gpu"]["unit_table"] = json!("xctrace");
    report["results"]["units"] = json!([memory_entry(&layout, 0), memory_entry(&layout, 1)]);
    let at = layout
        .chip_units
        .iter()
        .position(|u| *u == "External memory")
        .unwrap();
    let mut samples = format!("t_start_s,t_end_s,{}_pct\n", layout.key("External memory"));
    for sample in &found.samples {
        let rel = |ns: u64| (ns as f64 - cap.t_start() as f64) / 1e9;
        let value = sample.values[at] * counter;
        writeln!(
            samples,
            "{},{},{value}",
            rel(sample.start_ns),
            rel(sample.end_ns)
        )
        .unwrap();
    }
    let load: Vec<String> = cap
        .stdout
        .lines()
        .map(|l| match l.split_once(" gbps=") {
            Some((head, v)) => format!("{head} gbps={}", v.parse::<f64>().unwrap() * wall),
            None => l.to_string(),
        })
        .collect();
    RunText {
        load: load.join("\n"),
        report: report.to_string(),
        samples,
        counters: cap.counters_csv.into(),
        gpu_util: String::new(),
    }
}

/// Unit `i` of the layout the M4 Max's counters give today, as `report.json` writes it.
fn memory_entry(layout: &crate::collect::Layout, i: usize) -> Value {
    let name = layout.chip_units[i];
    json!({
        "key": layout.key(name),
        "name": name,
        "class": if i == 0 { "compute" } else { "memory" },
        "recipe": crate::run::recipe_json(layout.unit_info[i].recipe.as_ref().unwrap()),
    })
}

/// `run`'s report with the memory unit the recorded full report lacks.
fn with_memory(mut run: RunText) -> RunText {
    let copy: Value = serde_json::from_str(&copy_run(1.0, 1.0).report).unwrap();
    edited(&mut run, |r| {
        r["results"]["units"] = copy["results"]["units"].clone();
    });
    run
}

/// A run folder of the lando proof, as `calibrate --out` left it.
fn proof(case: &str) -> RunText {
    proof_in("m4max_cal_proof", case)
}

fn proof_in(folder: &str, case: &str) -> RunText {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/testdata")
        .join(folder);
    read_run(&dir.join(case), &dir.join(format!("{case}.load.txt"))).unwrap()
}

fn recorded_case(case: Case, _: &Path, _: &Path) -> Result<RunText> {
    Ok(match case {
        Case::Copy(_) => proof(&case.name()),
        Case::Full => with_memory(recorded_full()),
        Case::Half => recorded_half(),
        Case::Step => RunText {
            load: STEP_LOAD.into(),
            report: report_of(STEP),
            samples: STEP_SAMPLES.into(),
            counters: STEP_COUNTERS.into(),
            gpu_util: STEP_GPU_UTIL.into(),
        },
    })
}

/// `check` over `measure`, with a fake swiftc: what it gave, and the folders it left in
/// the temporary one.
fn checked(
    name: &str,
    swiftc: &str,
    measure: &dyn Fn(Case, &Path, &Path) -> Result<RunText>,
) -> (Finished, usize) {
    let (dir, tmp) = (scratch(name), scratch("tmp"));
    let finished = check(&dir.join("o"), swiftc, &tmp, measure).unwrap();
    let left = std::fs::read_dir(&tmp).unwrap().count();
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(tmp);
    (finished, left)
}

fn exit_of(f: Finished) -> Option<u8> {
    f.err()
}

#[test]
fn no_swiftc_is_exit_2_with_one_line_and_no_folder() {
    let dir = scratch("noswift");
    let out = dir.join("o");
    let tmp = scratch("tmp");
    let f = check(&out, "/nonexistent/swiftc", &tmp, &recorded_case).unwrap();
    assert_eq!(exit_of(f), Some(2));
    assert!(!out.exists(), "no folder made before the check can run");
    assert_eq!(
        swiftc_version("/nonexistent/swiftc").unwrap_err(),
        "swiftc is unavailable"
    );
}

#[test]
fn a_failed_compile_is_exit_2_and_leaves_no_temporary_folder() {
    let (f, left) = checked("badcompile", &fake_swiftc(false), &recorded_case);
    assert_eq!(exit_of(f), Some(2));
    assert_eq!(left, 0);
}

#[test]
fn exit_numbers_are_read_from_an_exit_code() {
    for n in [0, 2, 129, 130, 143, 255] {
        assert_eq!(exit_number(ExitCode::from(n)), Some(n));
    }
}

/// `check` over a `run` that ends with `code` and writes no report.
fn check_with_run_exit(code: u8) -> (Option<u8>, Vec<Case>, usize) {
    let ran = std::cell::RefCell::new(Vec::new());
    let measure = |case: Case, load: &Path, out: &Path| {
        ran.borrow_mut().push(case);
        measure_with(case, load, out, &|_| Ok(ExitCode::from(code)))
    };
    let (f, left) = checked("runexit", &fake_swiftc(true), &measure);
    (exit_of(f), ran.into_inner(), left)
}

#[test]
fn a_run_that_exits_130_or_143_is_a_stop() {
    for code in [129, 130, 143] {
        let (status, ran, left) = check_with_run_exit(code);
        assert_eq!(status, Some(130), "run exit {code}");
        assert_eq!(ran, [Case::Full]);
        assert_eq!(left, 0);
    }
}

#[test]
fn a_run_that_exits_otherwise_is_a_failed_case_not_a_stop() {
    let (status, ran, _) = check_with_run_exit(3);
    assert_eq!(status, Some(2), "no report, so no record");
    assert_eq!(ran, [Case::Full, Case::Step, Case::Half]);
}

#[test]
fn a_whole_check_on_recorded_runs_hands_the_record_its_facts() {
    let (f, left) = checked("whole", &fake_swiftc(true), &recorded_case);
    assert_eq!(left, 0);
    let Ok(done) = f else {
        panic!("the check ended without verdicts")
    };
    assert_eq!(done.swiftc_version, "fake swiftc 1.0");
    let names: Vec<&str> = done.verdicts.iter().map(|v| v.name).collect();
    let five = [
        "fp32",
        "edge",
        "idle",
        "half_duty",
        "copy_2048",
        "copy_1024",
        "memory",
    ];
    assert_eq!(names, five);
    assert_eq!(done.verdicts[3].result, Outcome::Reported);
    assert!(done.verdicts[3]
        .detail
        .starts_with("no reading: 0 whole seconds of the load covered by kept bins"));
    let record = serde_json::to_value(&done.verdicts[3]).unwrap();
    assert_eq!(record["result"], "reported");
    assert!(record.get("measured").is_none());
    assert_eq!(exit_status(&done.verdicts), 0);
    assert_eq!(done.gpu.name, "Apple M4 Max (40-core GPU)");
    assert_eq!(done.gpu.unit_table, "xctrace");
    assert_eq!(
        (done.unit.key.as_str(), done.unit.name.as_str()),
        ("fp32", "FP32")
    );
    assert_eq!(done.unit.recipe, json!({"metric": "F32 Utilization"}));
}

#[test]
fn a_run_that_fails_leaves_the_others_to_finish() {
    let measure = |case: Case, l: &Path, o: &Path| {
        if case == Case::Step {
            bail!("xctrace stopped")
        }
        recorded_case(case, l, o)
    };
    let (f, _) = checked("onefails", &fake_swiftc(true), &measure);
    let Ok(done) = f else {
        panic!("the check ended without verdicts")
    };
    assert_eq!(exit_status(&done.verdicts), 2);
    assert_eq!(done.verdicts[0].result, Outcome::Pass);
    assert!(done.verdicts[1]
        .detail
        .contains("the step run failed: xctrace stopped"));
}

#[test]
fn a_half_duty_run_that_fails_or_cannot_be_read_leaves_no_record() {
    let failing = |case: Case, l: &Path, o: &Path| {
        if case == Case::Half {
            bail!("xctrace stopped")
        }
        recorded_case(case, l, o)
    };
    let (f, _) = checked("halffails", &fake_swiftc(true), &failing);
    assert_eq!(exit_of(f), Some(2));
    let unreadable = |case: Case, l: &Path, o: &Path| {
        let mut run = recorded_case(case, l, o)?;
        if case == Case::Half {
            run.gpu_util = String::new();
        }
        Ok(run)
    };
    let (f, _) = checked("halfunread", &fake_swiftc(true), &unreadable);
    assert_eq!(exit_of(f), Some(2));
}

#[test]
fn a_report_without_a_unit_table_is_named_in_the_error() {
    let mut run = recorded_full();
    edited(&mut run, |r| r["gpu"]["unit_table"] = Value::Null);
    let e = identity(&run.report).err().unwrap().to_string();
    assert_eq!(e, "the report has no /gpu/unit_table");
}

#[test]
fn the_load_source_has_the_step_mode() {
    assert!(LOAD_SOURCE.contains("mode == \"step\""));
    assert!(LOAD_SOURCE.contains("step_epoch="));
}

/// The five recorded runs as `calibrate --out` leaves them in a folder: `<case>/` with the
/// report's files, and `<case>.load.txt`.
pub(crate) fn write_recorded_runs(dir: &Path) {
    let cases = [
        Case::Full,
        Case::Step,
        Case::Half,
        Case::Copy(2048),
        Case::Copy(1024),
    ];
    for case in cases {
        let run = recorded_case(case, dir, dir).unwrap();
        let folder = dir.join(case.name());
        std::fs::create_dir_all(&folder).unwrap();
        for (file, text) in [
            ("report.json", &run.report),
            ("samples.csv", &run.samples),
            ("counters.csv", &run.counters),
            ("gpu_util.csv", &run.gpu_util),
        ] {
            std::fs::write(folder.join(file), text).unwrap();
        }
        std::fs::write(dir.join(format!("{}.load.txt", case.name())), &run.load).unwrap();
    }
}

/// The check's result over the three recorded scenarios, for the record's tests.
pub(crate) fn recorded_done() -> Done {
    let (f, _) = checked("done", &fake_swiftc(true), &recorded_case);
    f.unwrap_or_else(|status| panic!("the recorded check ended with status {status}"))
}

#[test]
fn a_copy_load_is_read_against_its_own_bytes() {
    let v = judge_copy("copy_1024", &copy_run(1.0, 1.0));
    assert_eq!(v.result, Outcome::Reported, "{}", v.detail);
    assert!(!v.gated);
    assert!(
        (v.numbers["counter_pct"] - 83.2).abs() < 0.3,
        "{}",
        v.detail
    );
    assert!((v.numbers["wall_gbs"] - 453.1).abs() < 3.0, "{}", v.detail);
    assert!(v.numbers["diff_pct"].abs() < 1.5, "{}", v.detail);
    assert!(
        (v.numbers["implied_peak_gbs"] - 546.0).abs() < 8.0,
        "{}",
        v.detail
    );
}

/// `judge_memory` over the recording as two loads: the second one's own bytes scaled by
/// `wall` and its counter by `counter`, as the recording is the only copy capture on file.
fn memory_over(wall: f64, counter: f64) -> Verdict {
    let loads = [
        judge_copy("copy_2048", &copy_run(1.0, 1.0)),
        judge_copy("copy_1024", &copy_run(wall, counter)),
    ];
    judge_memory(&loads)
}

#[test]
fn memory_passes_when_the_implied_peaks_agree_and_the_share_is_over_80() {
    let v = memory_over(1.0, 1.0);
    assert_eq!(v.result, Outcome::Pass, "{}", v.detail);
    assert!(v.numbers["spread_pct"] < 0.001, "{}", v.detail);
    assert!((v.numbers["ceiling_pct"] - 83.2).abs() < 0.3);
    assert_eq!(memory_over(1.02, 1.0).result, Outcome::Pass);
}

#[test]
fn memory_fails_when_the_implied_peaks_spread_over_3_percent() {
    let v = memory_over(1.05, 1.0);
    assert_eq!(v.result, Outcome::Fail, "{}", v.detail);
    assert!((v.numbers["spread_pct"] - 4.76).abs() < 0.1, "{}", v.detail);
    assert!(v.detail.contains("maximum: 3%"), "{}", v.detail);
}

#[test]
fn memory_fails_under_80_percent_of_the_published_peak() {
    let loads = [
        judge_copy("copy_2048", &copy_run(0.9, 0.9)),
        judge_copy("copy_1024", &copy_run(0.9, 0.9)),
    ];
    let v = judge_memory(&loads);
    assert_eq!(v.result, Outcome::Fail, "{}", v.detail);
    assert!(v.numbers["spread_pct"] < 0.001);
    assert!((v.numbers["lowest_pct"] - 74.9).abs() < 0.3, "{}", v.detail);
}

#[test]
fn a_copy_load_that_cannot_be_read_says_what_is_missing() {
    let mut run = copy_run(1.0, 1.0);
    edited(&mut run, |r| r["results"]["units"] = json!([]));
    let v = judge_copy("copy_1024", &run);
    assert_eq!(v.result, Outcome::CannotCheck);
    assert!(v.detail.contains("no memory unit"), "{}", v.detail);
    let mut no_peak = copy_run(1.0, 1.0);
    edited(&mut no_peak, |r| {
        r["gpu"]["name"] = json!("Apple M4 Max (32-core GPU)")
    });
    assert!(judge_copy("copy_1024", &no_peak)
        .detail
        .contains("no published memory bandwidth"));
}

/// `csv` with the cell of line `line` (1 is the first row) in column `col` replaced.
fn corrupt(csv: &str, line: usize, col: &str, to: &str) -> String {
    let col = csv
        .lines()
        .next()
        .unwrap()
        .split(',')
        .position(|h| h == col)
        .unwrap();
    (csv.lines().enumerate())
        .map(|(n, l)| {
            let mut cells: Vec<&str> = l.split(',').collect();
            if n == line {
                cells[col] = to;
            }
            cells.join(",")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn a_bad_cell_among_valid_samples_is_an_error_naming_the_row_and_the_column() {
    for bad in ["", "NaN", "inf", "x"] {
        let mut copy = copy_run(1.0, 1.0);
        copy.samples = corrupt(&copy.samples, 30, "external_memory_pct", bad);
        let v = judge_copy("copy_1024", &copy);
        assert_eq!(v.result, Outcome::CannotCheck, "{bad}");
        assert!(
            v.detail
                .contains("samples.csv line 31: external_memory_pct"),
            "{}",
            v.detail
        );
        let mut full = recorded_full();
        full.samples = corrupt(&full.samples, 40, "fp32_pct", bad);
        let v = judge_full(&full);
        assert_eq!(v.result, Outcome::CannotCheck, "{bad}");
        assert!(
            v.detail.contains("samples.csv line 41: fp32_pct"),
            "{}",
            v.detail
        );
    }
    let mut times = copy_run(1.0, 1.0);
    times.samples = corrupt(&times.samples, 5, "t_start_s", "");
    assert!(judge_copy("copy_1024", &times)
        .detail
        .contains("line 6: t_start_s"));
}

#[test]
fn the_copy_load_takes_its_size_as_its_fourth_argument() {
    assert_eq!(Case::Copy(2048).load_args(), ["copy", "16", "1", "2048"]);
    assert_eq!(Case::Copy(1024).name(), "copy-1024");
    assert!(LOAD_SOURCE.contains("copy's SIZE_MIB"));
}

#[test]
fn a_chip_with_a_memory_unit_runs_five_cases_and_judges_the_memory() {
    let ran = std::cell::RefCell::new(Vec::new());
    let measure = |case: Case, l: &Path, o: &Path| {
        ran.borrow_mut().push(case);
        recorded_case(case, l, o)
    };
    let (f, _) = checked("five", &fake_swiftc(true), &measure);
    let done = f.expect("the check finished");
    assert_eq!(
        *ran.borrow(),
        [
            Case::Full,
            Case::Step,
            Case::Half,
            Case::Copy(2048),
            Case::Copy(1024)
        ]
    );
    let names: Vec<&str> = done.verdicts.iter().map(|v| v.name).collect();
    assert_eq!(
        names,
        [
            "fp32",
            "edge",
            "idle",
            "half_duty",
            "copy_2048",
            "copy_1024",
            "memory"
        ]
    );
    assert_eq!(exit_status(&done.verdicts), 0);
    assert_eq!(done.memory.unwrap().key, "external_memory");
}

#[test]
fn a_chip_without_a_memory_unit_runs_three_cases() {
    let ran = std::cell::RefCell::new(Vec::new());
    let measure = |case: Case, l: &Path, o: &Path| {
        ran.borrow_mut().push(case);
        let mut run = recorded_case(case, l, o)?;
        edited(&mut run, |r| {
            r["results"]["units"] = json!([r["results"]["units"][0].clone()])
        });
        Ok(run)
    };
    let (f, _) = checked("three", &fake_swiftc(true), &measure);
    assert!(f.expect("the check finished").memory.is_none());
    assert_eq!(ran.borrow().len(), 3);
}

#[test]
fn a_copy_run_that_fails_or_cannot_be_read_leaves_no_record() {
    let failing = |case: Case, l: &Path, o: &Path| match case {
        Case::Copy(1024) => bail!("xctrace stopped"),
        _ => recorded_case(case, l, o),
    };
    let (f, _) = checked("copyfails", &fake_swiftc(true), &failing);
    assert_eq!(exit_of(f), Some(2));
    let unread = |case: Case, l: &Path, o: &Path| {
        let mut run = recorded_case(case, l, o)?;
        if case == Case::Copy(2048) {
            run.samples = String::new();
        }
        Ok(run)
    };
    let (f, _) = checked("copyunread", &fake_swiftc(true), &unread);
    assert_eq!(exit_of(f), Some(2));
}

#[test]
fn the_real_2_gib_and_1_gib_copy_runs_pass_memory_with_the_peak_unconfirmed() {
    let loads = [
        judge_copy("copy_2048", &proof("copy-2048")),
        judge_copy("copy_1024", &proof("copy-1024")),
    ];
    for v in &loads {
        assert_eq!(v.result, Outcome::Reported, "{}", v.detail);
    }
    assert!(
        (loads[0].numbers["wall_gbs"] - 455.3).abs() < 0.1,
        "{}",
        loads[0].detail
    );
    assert!(
        (loads[0].numbers["counter_pct"] - 83.6).abs() < 0.05,
        "{}",
        loads[0].detail
    );
    assert!(
        (loads[1].numbers["counter_pct"] - 83.2).abs() < 0.05,
        "{}",
        loads[1].detail
    );
    let v = judge_memory(&loads);
    assert_eq!(v.result, Outcome::Pass, "{}", v.detail);
    assert!(v.numbers["spread_pct"].abs() < 0.05, "{}", v.detail);
}

/// The check replayed over a recorded folder of `src/testdata/`.
pub(crate) fn replayed(folder: &str) -> Done {
    let out = scratch("proof-out").join("cal");
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/testdata")
        .join(folder);
    replay(&out, &src)
        .unwrap()
        .unwrap_or_else(|s| panic!("status {s}"))
}

#[test]
fn the_m4_max_proof_folder_replays_to_the_verdicts_it_wrote() {
    replays_to_its_record("m4max_cal_proof");
}

#[test]
fn the_m1_ultra_proof_folder_replays_to_the_verdicts_it_wrote() {
    replays_to_its_record("m1ultra_cal_proof");
}

fn replays_to_its_record(folder: &str) {
    let done = replayed(folder);
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/testdata");
    let wrote: Value = serde_json::from_str(
        &std::fs::read_to_string(path.join(folder).join("calibration.json")).unwrap(),
    )
    .unwrap();
    let mut want: Vec<Value> = (wrote["units"].as_array().unwrap().iter())
        .flat_map(|u| u["loads"].as_array().unwrap().clone())
        .collect();
    want.extend([
        wrote["known_load"]["step"].clone(),
        wrote["known_load"]["idle"].clone(),
    ]);
    let text = serde_json::to_string(&done.verdicts).unwrap();
    let mut got: Vec<Value> = serde_json::from_str(&text).unwrap();
    let memory = got.iter().position(|v| v["name"] == "memory").unwrap();
    assert_eq!(got.remove(memory)["result"], wrote["units"][1]["verdict"]);
    let by_name = |a: &Value, b: &Value| a["name"].as_str().cmp(&b["name"].as_str());
    want.sort_by(by_name);
    got.sort_by(by_name);
    assert_eq!(got.len(), want.len());
    for (got, want) in got.iter().zip(&want) {
        let (mut g, mut w) = (got.clone(), want.clone());
        let numbers = (g["numbers"].take(), w["numbers"].take());
        assert_eq!(g, w);
        for (key, value) in numbers.1.as_object().unwrap() {
            let (a, b) = (numbers.0[key].as_f64().unwrap(), value.as_f64().unwrap());
            assert!((a - b).abs() <= b.abs() * 1e-9, "{key}: {a} against {b}");
        }
    }
    assert_eq!(done.swiftc_version, "swiftc replay (no compiler)");
}

#[test]
fn the_m1_ultra_runs_read_their_fp32_fp16_and_memory() {
    let full = judge_full(&proof_in("m1ultra_cal_proof", "full"));
    assert_eq!(full.result, Outcome::Pass, "{}", full.detail);
    assert!(
        (full.numbers["read_pct"] - 36.64).abs() < 0.005,
        "{}",
        full.detail
    );
    assert!((full.numbers["expected_pct"] - 36.68).abs() < 0.005);
    let loads = [
        judge_copy("copy_2048", &proof_in("m1ultra_cal_proof", "copy-2048")),
        judge_copy("copy_1024", &proof_in("m1ultra_cal_proof", "copy-1024")),
    ];
    assert!((loads[0].numbers["counter_pct"] - 100.0).abs() < 0.05);
    assert!((loads[1].numbers["counter_pct"] - 98.8).abs() < 0.05);
    let memory = judge_memory(&loads);
    assert_eq!(memory.result, Outcome::Pass, "{}", memory.detail);
}
