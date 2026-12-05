use super::*;
use crate::collect::apple::calibrate::tests::write_recorded_runs;
use serde_json::Value;
use std::path::Path;

#[derive(clap::Parser)]
struct Cli {
    #[command(flatten)]
    options: Options,
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "diescope-mac-cal-{}-{name}-{}",
        std::process::id(),
        crate::time::now_ns()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn opts(out: &Path) -> Options {
    let argv = ["calibrate", "--out", out.to_str().unwrap()];
    <Cli as clap::Parser>::try_parse_from(argv).unwrap().options
}

#[test]
fn a_replayed_mac_check_writes_its_record_where_a_later_run_reads_it() {
    let (runs, data, out) = (scratch("runs"), scratch("data"), scratch("out").join("cal"));
    write_recorded_runs(&runs);
    let at = |g: &record::GpuInfo| record::path(None, g).map(|p| data.join(p.file_name().unwrap()));
    let exit = mac_in(opts(&out), Some(runs), &at).unwrap();
    assert_eq!(format!("{exit:?}"), format!("{:?}", ExitCode::SUCCESS));
    let saved: Vec<_> = std::fs::read_dir(&data).unwrap().flatten().collect();
    assert_eq!(saved.len(), 1);
    let record = json(&saved[0].path());
    assert_eq!(record, json(&out.join("calibration.json")));
    assert_eq!(record["kind"], "calibration");
    assert_eq!(record["schema"], 7);
    assert_eq!(record["gpu"]["unit_table"], "xctrace");
    assert_eq!(record["known_load"]["establishes_peak"], false);
    let names: Vec<&str> = (record["units"].as_array().unwrap().iter())
        .map(|u| u["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["FP32", "External memory"]);
    for unit in record["units"].as_array().unwrap() {
        assert_eq!(unit["verdict"], "pass", "{unit}");
        assert_eq!(unit["peak_unconfirmed"], true);
    }
}

#[test]
fn a_replay_of_a_folder_missing_a_run_writes_no_record() {
    let (runs, data, out) = (scratch("runs"), scratch("data"), scratch("out").join("cal"));
    write_recorded_runs(&runs);
    std::fs::remove_dir_all(runs.join("half")).unwrap();
    let at = |g: &record::GpuInfo| record::path(None, g).map(|p| data.join(p.file_name().unwrap()));
    let exit = mac_in(opts(&out), Some(runs), &at).unwrap();
    assert_eq!(format!("{exit:?}"), format!("{:?}", ExitCode::from(2)));
    assert_eq!(std::fs::read_dir(&data).unwrap().count(), 0);
}
