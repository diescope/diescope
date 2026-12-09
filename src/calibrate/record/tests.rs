use super::*;
use std::ffi::OsString;

fn gpu(driver: Option<&str>) -> GpuInfo {
    GpuInfo {
        name: "NVIDIA GeForce RTX 5070 Ti Laptop GPU".into(),
        driver: driver.map(String::from),
        chip: "GB205".into(),
        unit_table: "Blackwell".into(),
    }
}

#[test]
fn utc_writes_a_known_epoch_value_in_the_old_records_form() {
    assert_eq!(utc(0), "1970-01-01T00:00:00Z");
    assert_eq!(utc(1_760_205_065), "2025-10-11T17:51:05Z");
    assert_eq!(utc(1_709_208_000), "2024-02-29T12:00:00Z");
}

#[test]
fn the_data_folder_is_xdg_data_home_else_under_home() {
    let os = |s: &str| Some(OsString::from(s));
    assert_eq!(
        data_dir(os("/x"), os("/h")).unwrap(),
        Path::new("/x/diescope/calibrations")
    );
    assert_eq!(
        data_dir(os(""), os("/h")).unwrap(),
        Path::new("/h/.local/share/diescope/calibrations")
    );
    let e = data_dir(None, os("")).unwrap_err().to_string();
    assert_eq!(
        e,
        "no folder for the record: HOME and XDG_DATA_HOME are unset, and --out isn't given"
    );
}

#[test]
fn a_record_file_is_named_for_the_gpu_driver_and_table() {
    let out = path(Some(Path::new("c.json")), &gpu(None)).unwrap();
    assert_eq!(out, Path::new("c.json"));
    assert_eq!(
        words("NVIDIA GeForce RTX 5070 Ti Laptop GPU"),
        "nvidia-geforce-rtx-5070-ti-laptop-gpu"
    );
    assert_eq!(words("610.57.04"), "610.57.04");
}

fn mi300x_record(heat_limit: Option<String>) -> Record {
    let layout = crate::collect::amd::units::layout_for(Some("gfx942"), "AMD Instinct MI300X");
    let r = crate::calibrate::recording::load("mi300x_full").unwrap();
    let tensor = Default::default();
    build(
        Input {
            gpu: GpuInfo {
                name: "AMD Instinct MI300X".into(),
                driver: None,
                chip: r.chip.clone(),
                unit_table: "gfx942".into(),
            },
            layout: &layout,
            quick: false,
            steps: crate::calibrate::rig::FULL,
            geometry: r.geometry(tensor),
            runs: r.runs("gfx942", tensor).unwrap(),
            heat_limit,
        },
        0,
    )
}

#[test]
fn a_record_states_the_hotspot_limit_and_its_source_and_the_report_prints_it() {
    let line = "hotspot limit 100 °C from table; amd-smi reports none on this VF";
    let record = mi300x_record(Some(line.into()));
    let v: Value = serde_json::to_value(&record).unwrap();
    assert_eq!(v["hotspot_limit"], line);
    assert!(crate::calibrate::report::render(&record)
        .lines()
        .any(|l| l == line));
}

#[test]
fn a_record_without_a_heat_limit_has_no_hotspot_limit_field() {
    let v: Value = serde_json::to_value(mi300x_record(None)).unwrap();
    assert!(v.get("hotspot_limit").is_none(), "{v}");
}

#[test]
fn a_recorded_mac_check_writes_passes_with_the_peak_unconfirmed() {
    let done = crate::collect::apple::calibrate::tests::recorded_done();
    let r = serde_json::to_value(build_apple(&done, 1_760_205_065)).unwrap();
    assert_eq!(r["date"], "2025-10-11T17:51:05Z");
    let fp32 = r["units"][0]["ceiling_pct"].as_f64().unwrap();
    assert!((fp32 - 89.365437).abs() < 1e-5, "{fp32}");
    assert_eq!(r["known_load"]["establishes_peak"], false);
    assert!(r["known_load"]["swiftc_version"].is_string());
    let units = r["units"].as_array().unwrap();
    assert!(!units.is_empty());
    for u in units {
        assert_eq!(u["verdict"], "pass", "{u}");
        assert_eq!(u["peak_unconfirmed"], true);
        assert!(u["ceiling_pct"].is_number());
    }
}
