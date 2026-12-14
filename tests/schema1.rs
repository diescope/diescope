//! Schema 1 as `diescope run --report` writes it, pinned as literal data.

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

const FILES: [&str; 4] = ["chart.csv", "gpu_util.csv", "report.json", "samples.csv"];
const CHART_HEADER: &str = "t_start_s,t_end_s,gpu_util_pct,die_util_pct";
const GPU_UTIL_HEADER: &str = "t_start_s,t_end_s,gpu_util_pct,source";

const REQUIRED: &[(&str, &str)] = &[
    ("schema", "number"),
    ("method", "number"),
    ("diescope", "object"),
    ("diescope.version", "string"),
    ("created_unix_s", "number"),
    ("command", "array"),
    ("command[]", "string"),
    ("exit_code", "number|null"),
    ("killed_by_signal", "number|null"),
    ("stopped_by_signal", "number|null"),
    ("elapsed_s", "number"),
    ("gpu", "object"),
    ("gpu.index", "number"),
    ("gpu.name", "string"),
    ("gpu.pci_bus_id", "string"),
    ("gpu.driver", "string|null"),
    ("gpu.architecture", "string|null"),
    ("gpu.compute_capability", "string|null"),
    ("gpu.chip", "string"),
    ("gpu.unit_table", "string|null"),
    ("measurement", "object"),
    ("measurement.chip_source", "string"),
    ("measurement.chip_counters", "bool"),
    ("measurement.interval_ms", "number"),
    ("measurement.interval_ms_measured", "number|null"),
    ("measurement.gpu_util_source", "string"),
    ("measurement.gpu_util_note", "string|null"),
    ("results", "object"),
    ("results.die_util_algorithm", "string"),
    ("results.gpu_util_pct", "number|null"),
    ("results.gpu_util_coverage", "number"),
    ("results.die_util_pct", "number|null"),
    ("results.compute_util_pct", "number|null"),
    ("results.memory_util_pct", "number|null"),
    ("results.engine_util_pct", "number|null"),
    ("results.limiting_unit", "string|null"),
    ("results.limiting_class", "string|null"),
    ("results.gap_points", "number|null"),
    ("results.chip_coverage", "number|null"),
    ("results.units", "array|null"),
    ("results.units[]", "object"),
    ("results.units[].key", "string"),
    ("results.units[].name", "string"),
    ("results.units[].class", "string"),
    ("results.units[].meaning", "string|null"),
    ("results.units[].pct", "number|null"),
    ("results.units[].available", "number"),
    ("results.units[].recipe", "object|null"),
    ("results.units[].note", "string|null"),
    ("results.diagnostics", "array|null"),
    ("results.diagnostics[]", "object"),
    ("results.diagnostics[].key", "string"),
    ("results.diagnostics[].name", "string"),
    ("results.diagnostics[].pct", "number|null"),
    ("results.diagnostics[].recipe", "object|null"),
    ("results.diagnostics[].definition", "string|null"),
    ("results.rates", "array|null"),
    ("results.rates[]", "object"),
    ("results.rates[].unit", "string"),
    ("results.rates[].quantity", "string"),
    ("results.rates[].per_s", "number|null"),
    ("calibration", "object"),
    ("calibration.label", "string"),
    ("calibration.record", "string|null"),
    ("calibration.method", "number|null"),
    ("notes", "array"),
    ("notes[]", "string"),
];

const RECIPE_PATHS: &[(&str, &str)] = &[
    ("metric", "string"),
    ("times", "number"),
    ("mean_of", "array"),
    ("mean_of[]", "string"),
    ("bytes_over_peak", "object"),
    ("bytes_over_peak.read", "string"),
    ("bytes_over_peak.write", "string"),
    ("bytes_over_peak.peak", "string"),
    ("device", "object"),
    ("device.tool", "string"),
    ("device.field", "string"),
];

const RECIPE_VARIANTS: &[&[&str]] = &[
    &["metric"],
    &["mean_of"],
    &["metric", "times"],
    &["bytes_over_peak"],
    &["device"],
];

const RECIPE_BASES: [&str; 2] = ["results.units[].recipe", "results.diagnostics[].recipe"];

fn pins() -> BTreeMap<String, &'static str> {
    let mut m: BTreeMap<String, &'static str> =
        REQUIRED.iter().map(|(p, t)| (p.to_string(), *t)).collect();
    for base in RECIPE_BASES {
        for (p, t) in RECIPE_PATHS {
            if base == RECIPE_BASES[0] || *p == "metric" {
                m.insert(format!("{base}.{p}"), t);
            }
        }
    }
    m
}

fn kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn children<'a>(pins: &'a BTreeMap<String, &str>, path: &str) -> Vec<&'a str> {
    let prefix = if path.is_empty() {
        String::new()
    } else {
        format!("{path}.")
    };
    pins.keys()
        .filter_map(|p| p.strip_prefix(&prefix))
        .filter(|rest| !rest.contains(['.', '[']))
        .collect()
}

fn check_value(pins: &BTreeMap<String, &str>, seen: &mut BTreeSet<String>, path: &str, v: &Value) {
    if !path.is_empty() {
        seen.insert(path.to_string());
        let want = pins
            .get(path)
            .unwrap_or_else(|| panic!("unpinned path {path}"));
        let got = kind(v);
        assert!(
            want.split('|').any(|w| w == got),
            "{path} is {got}, pinned {want}"
        );
    }
    match v {
        Value::Object(m) => {
            let kids = children(pins, path);
            for k in m.keys() {
                assert!(kids.contains(&k.as_str()), "unpinned key {k} under {path}");
            }
            if RECIPE_BASES.contains(&path) {
                let mut keys: Vec<&str> = m.keys().map(String::as_str).collect();
                keys.sort_unstable();
                assert!(
                    RECIPE_VARIANTS.iter().any(|v| **v == *keys),
                    "{path} has keys {keys:?}, no recipe variant"
                );
            } else {
                for k in kids {
                    assert!(m.contains_key(k), "{path} lacks {k}");
                }
            }
            for (k, x) in m {
                let child = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                check_value(pins, seen, &child, x);
            }
        }
        Value::Array(a) => {
            for x in a {
                check_value(pins, seen, &format!("{path}[]"), x);
            }
        }
        _ => {}
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut n: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    n.sort();
    n
}

fn header(dir: &Path, name: &str) -> String {
    let text = std::fs::read_to_string(dir.join(name)).unwrap();
    text.lines().next().unwrap_or("").to_string()
}

/// Checks a report folder against schema 1. `samples_header` is the one pin that
/// follows the device: its columns are the device's units.
pub fn check_schema1(dir: &Path, samples_header: &str) -> BTreeSet<String> {
    assert_eq!(names(dir), FILES, "files in {}", dir.display());
    let text = std::fs::read_to_string(dir.join("report.json")).unwrap();
    let report: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(report["schema"], 1);

    let mut seen = BTreeSet::new();
    check_value(&pins(), &mut seen, "", &report);

    assert_eq!(header(dir, "samples.csv"), samples_header);
    assert_eq!(header(dir, "gpu_util.csv"), GPU_UTIL_HEADER);
    assert_eq!(header(dir, "chart.csv"), CHART_HEADER);
    seen
}

const FAKE_SAMPLES_HEADER: &str = "t_start_s,t_end_s,die_util_pct,tensor_pct,fp32_pct,int_logic_pct,load_store_pct,l1_pct,l2_pct,dram_pct,video_encode_pct,video_decode_pct,sm_active_pct,occupancy_pct,fma_heavy_pct,fma_lite_pct,dram_throughput_pct,dram_bytes_per_s";

const TURING_SAMPLES_HEADER: &str = "t_start_s,t_end_s,die_util_pct,tensor_pct,fp32_pct,int_logic_pct,load_store_pct,l1_pct,l2_pct,dram_pct,video_encode_pct,video_decode_pct,sm_active_pct,occupancy_pct";

fn fake_run(dir: &Path, arch: Option<&str>) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_diescope"));
    if let Some(a) = arch {
        cmd.env("DIESCOPE_FAKE_ARCH", a);
    }
    let o = cmd
        .args(["run", "--report"])
        .arg(dir)
        .args(["--", "sleep", "1"])
        .env("DIESCOPE_TEST", "fake-device")
        .env("DIESCOPE_SAMPLER_ARGS", "--fake-value 40")
        .output()
        .unwrap();
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
}

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn folder(name: &str, arch: Option<&str>, edit: impl FnOnce(&Path)) -> Folder {
    let dir = std::env::temp_dir().join(format!("diescope-schema1-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let guard = Folder(dir);
    fake_run(&guard.0, arch);
    edit(&guard.0);
    guard
}

fn mutated_on(name: &str, arch: Option<&str>, edit: impl FnOnce(&mut Value)) -> Folder {
    folder(name, arch, |dir| {
        let path = dir.join("report.json");
        let text = std::fs::read_to_string(&path).unwrap();
        let mut report: Value = serde_json::from_str(&text).unwrap();
        edit(&mut report);
        std::fs::write(&path, serde_json::to_string(&report).unwrap()).unwrap();
    })
}

fn bad_header(name: &str, file: &str) -> Folder {
    folder(name, None, |dir| {
        let path = dir.join(file);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, format!("renamed,{text}")).unwrap();
    })
}

fn mutated(name: &str, edit: impl FnOnce(&mut Value)) -> Folder {
    mutated_on(name, None, edit)
}

fn check(f: &Folder) {
    check_schema1(&f.0, FAKE_SAMPLES_HEADER);
}

fn turing_units(r: &mut Value) -> &mut Vec<Value> {
    r["results"]["units"].as_array_mut().unwrap()
}

#[test]
fn the_fake_device_writes_schema_1() {
    check(&mutated("plain", |_| {}));
}

#[test]
fn empty_arrays_and_permitted_nulls_pass() {
    check(&mutated("empty", |r| {
        r["notes"] = Value::Array(vec![]);
        r["results"]["units"] = Value::Null;
        r["results"]["rates"] = Value::Null;
        r["results"]["diagnostics"] = Value::Array(vec![]);
    }));
}

#[test]
#[should_panic(expected = "no recipe variant")]
fn an_empty_recipe_fails() {
    check(&mutated("recipe", |r| {
        r["results"]["units"][0]["recipe"] = serde_json::json!({});
    }));
}

#[test]
#[should_panic(expected = "device lacks field")]
fn a_recipe_field_removed_fails() {
    check(&mutated("device", |r| {
        let units = r["results"]["units"].as_array_mut().unwrap();
        let u = units.iter_mut().find(|u| u["recipe"]["device"].is_object());
        u.unwrap()["recipe"]["device"]
            .as_object_mut()
            .unwrap()
            .remove("field");
    }));
}

#[test]
#[should_panic(expected = "lacks name")]
fn a_field_removed_from_one_element_fails() {
    check(&mutated("element", |r| {
        r["results"]["units"][1]
            .as_object_mut()
            .unwrap()
            .remove("name");
    }));
}

#[test]
#[should_panic(expected = "gpu.name is number")]
fn a_retyped_value_fails() {
    check(&mutated("retyped", |r| r["gpu"]["name"] = 1.into()));
}

#[test]
#[should_panic(expected = "unpinned key extra under ")]
fn an_added_top_level_key_fails() {
    check(&mutated("added", |r| r["extra"] = 1.into()));
}

#[test]
#[should_panic(expected = "unpinned key extra under results.units[]")]
fn an_added_nested_key_fails() {
    check(&mutated("nested", |r| {
        r["results"]["units"][0]["extra"] = 1.into();
    }));
}

#[test]
#[should_panic(expected = "unpinned key extra under results.units[].recipe.")]
fn an_added_recipe_key_fails() {
    check(&mutated("recipekey", |r| {
        let units = r["results"]["units"].as_array_mut().unwrap();
        let u = units.iter_mut().find(|u| u["recipe"]["device"].is_object());
        u.unwrap()["recipe"]["device"]["extra"] = 1.into();
    }));
}

#[test]
#[should_panic(expected = "assertion")]
fn a_wrong_schema_number_fails() {
    check(&mutated("schema", |r| r["schema"] = 2.into()));
}

#[test]
#[should_panic(expected = "files in")]
fn an_extra_file_fails() {
    check(&folder("extrafile", None, |d| {
        std::fs::write(d.join("extra.txt"), "x").unwrap();
    }));
}

#[test]
#[should_panic(expected = "files in")]
fn a_missing_file_fails() {
    check(&folder("missing", None, |d| {
        std::fs::remove_file(d.join("chart.csv")).unwrap();
    }));
}

#[test]
#[should_panic(expected = "renamed,t_start_s,t_end_s,die_util_pct")]
fn a_changed_samples_header_fails() {
    check(&bad_header("samples", "samples.csv"));
}

#[test]
#[should_panic(expected = "renamed,t_start_s,t_end_s,gpu_util_pct,source")]
fn a_changed_gpu_util_header_fails() {
    check(&bad_header("gpuutil", "gpu_util.csv"));
}

#[test]
#[should_panic(expected = "renamed,t_start_s,t_end_s,gpu_util_pct,die_util_pct")]
fn a_changed_chart_header_fails() {
    check(&bad_header("chart", "chart.csv"));
}

#[test]
fn a_turing_device_writes_schema_1() {
    let f = mutated_on("turing", Some("Turing"), |_| {});
    check_schema1(&f.0, TURING_SAMPLES_HEADER);
}

#[test]
#[should_panic(expected = "bytes_over_peak.peak is number")]
fn a_retyped_bytes_over_peak_fails() {
    let f = mutated_on("peak", Some("Turing"), |r| {
        let units = turing_units(r);
        let u = units
            .iter_mut()
            .find(|u| u["recipe"]["bytes_over_peak"].is_object());
        u.unwrap()["recipe"]["bytes_over_peak"]["peak"] = 1.into();
    });
    check_schema1(&f.0, TURING_SAMPLES_HEADER);
}

#[test]
#[should_panic(expected = "times is string")]
fn a_retyped_times_fails() {
    let f = mutated_on("times", Some("Turing"), |r| {
        let units = turing_units(r);
        let u = units.iter_mut().find(|u| u["recipe"]["times"].is_number());
        u.unwrap()["recipe"]["times"] = "x".into();
    });
    check_schema1(&f.0, TURING_SAMPLES_HEADER);
}

#[test]
fn every_pinned_path_is_written_by_a_real_run() {
    let ampere = mutated("seen-ampere", |_| {});
    let turing = mutated_on("seen-turing", Some("Turing"), |_| {});
    let mut seen = check_schema1(&ampere.0, FAKE_SAMPLES_HEADER);
    seen.extend(check_schema1(&turing.0, TURING_SAMPLES_HEADER));
    let unseen: Vec<_> = pins().into_keys().filter(|p| !seen.contains(p)).collect();
    assert!(unseen.is_empty(), "pins no layout writes: {unseen:?}");
}
