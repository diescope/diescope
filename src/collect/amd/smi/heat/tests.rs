use super::super::Status;
use super::*;
use anyhow::anyhow;
use std::cell::{Cell, RefCell};

const CAPTURE: &str = include_str!("testdata/amdsmi-temp-lucienne.txt");

/// Replays amd-smi: a value or an error for each metric, with amd-smi's text.
struct Replay {
    current: Result<i64, &'static str>,
    limit: Result<i64, &'static str>,
    calls: RefCell<Vec<u32>>,
}

impl Replay {
    fn of(current: i64, limit: i64) -> Replay {
        Replay {
            current: Ok(current),
            limit: Ok(limit),
            calls: RefCell::new(Vec::new()),
        }
    }
}

impl Raw for Replay {
    fn metric(&self, metric: u32) -> Result<i64> {
        self.calls.borrow_mut().push(metric);
        let r = if metric == CRITICAL {
            self.limit
        } else {
            self.current
        };
        r.map_err(|e| anyhow!(e))
    }
}

fn heat(current: i64, limit: i64) -> AmdHeat<Sensor<Replay>> {
    AmdHeat::with(Sensor::new(Replay::of(current, limit))).unwrap()
}

#[test]
fn the_sensor_asks_amd_smi_for_the_current_and_critical_metrics() {
    let h = heat(60, 105);
    assert_eq!(h.temperature().unwrap(), 60);
    assert_eq!(*h.sensor.raw.calls.borrow(), [CRITICAL, CURRENT]);
}

#[test]
fn a_load_stops_within_5_degrees_of_the_limit() {
    assert_eq!(
        heat(100, 105).stop_reason().unwrap().as_deref(),
        Some("the GPU reached 100 °C, near its 105 °C limit")
    );
    assert_eq!(heat(99, 105).stop_reason().unwrap(), None);
}

#[test]
fn a_load_starts_10_degrees_under_the_limit() {
    assert!(cool_enough(95, 105));
    assert!(!cool_enough(96, 105));
}

#[test]
fn a_gpu_that_cools_during_the_wait_may_start() {
    let temps = RefCell::new(vec![99, 97, 95].into_iter());
    let pauses = Cell::new(0);
    let why = cool_down(
        || Ok(temps.borrow_mut().next().unwrap()),
        105,
        || pauses.set(pauses.get() + 1),
    );
    assert_eq!(why.unwrap(), None);
    assert_eq!(pauses.get(), 2);
}

#[test]
fn a_gpu_still_hot_after_the_wait_does_not_start() {
    let pauses = Cell::new(0);
    let why = cool_down(|| Ok(99), 105, || pauses.set(pauses.get() + 1)).unwrap();
    assert_eq!(pauses.get(), 60);
    assert_eq!(
        why.as_deref(),
        Some("GPU at 99 °C after 60 s; needed 95 °C or less")
    );
}

#[test]
fn a_temperature_that_cannot_be_read_during_the_wait_is_an_error() {
    let n = Cell::new(0);
    let why = cool_down(
        || {
            n.set(n.get() + 1);
            if n.get() < 3 {
                Ok(99)
            } else {
                Err(anyhow!("amd-smi lost the sensor"))
            }
        },
        105,
        || {},
    );
    assert_eq!(why.unwrap_err().to_string(), "amd-smi lost the sensor");
}

#[test]
fn a_failed_limit_read_refuses_the_load_naming_the_input_and_amd_smis_text() {
    let raw = Replay {
        limit: Err("amdsmi_get_temp_metric: not supported (amd-smi status 2)"),
        ..Replay::of(60, 0)
    };
    let why = AmdHeat::with(Sensor::new(raw)).err().unwrap();
    assert_eq!(
        format!("{why:#}"),
        "hotspot critical limit: amdsmi_get_temp_metric: not supported (amd-smi status 2)"
    );
}

#[test]
fn a_failed_temperature_read_is_an_error_not_permission_to_continue() {
    let raw = Replay {
        current: Err("amdsmi_get_temp_metric: not supported (amd-smi status 2)"),
        ..Replay::of(0, 105)
    };
    let h = AmdHeat::with(Sensor::new(raw)).unwrap();
    for why in [h.stop_reason().err().unwrap(), h.wait_cool().err().unwrap()] {
        assert!(format!("{why:#}").starts_with("hotspot temperature: amdsmi_get_temp_metric"));
    }
}

#[test]
fn an_implausible_reading_is_an_error() {
    for bad in [0, -40, 201, i64::MAX] {
        let why = Sensor::new(Replay::of(bad, 105)).current().unwrap_err();
        assert_eq!(
            why.to_string(),
            format!("hotspot temperature: amd-smi read {bad} °C, which is not a plausible reading")
        );
    }
}

#[test]
fn the_recorded_igpu_has_an_edge_temperature_and_no_hotspot_or_limit() {
    assert!(CAPTURE.contains("\"value\": 38"));
    assert!(CAPTURE.contains("\"hotspot\": \"N/A\""));
    assert!(CAPTURE.contains("\"slowdown_hotspot_temperature\": \"N/A\""));
    let raw = Replay {
        current: Err("not available"),
        limit: Err("not available"),
        calls: RefCell::new(Vec::new()),
    };
    let why = AmdHeat::with(Sensor::new(raw)).err().unwrap();
    assert!(format!("{why:#}").starts_with("hotspot critical limit: not available"));
}

#[test]
fn a_limit_that_cannot_hold_the_start_margin_is_refused_naming_the_input() {
    for limit in [1, 9, 10] {
        let e = AmdHeat::with(Sensor::new(Replay::of(5, limit)))
            .err()
            .unwrap();
        assert_eq!(
            e.to_string(),
            format!(
                "hotspot critical limit: amd-smi read {limit} °C, which leaves no room \
                 for the 10 °C start margin"
            )
        );
    }
    let h = heat(1, 11);
    assert!(h.wait_cool().unwrap().is_none());
    assert_eq!(h.stop_reason().unwrap(), None);
}

thread_local! {
    static TEMP: Cell<(Status, i64)> = const { Cell::new((SUCCESS, 0)) };
}

unsafe extern "C" fn f_temp(_: Handle, _: u32, _: u32, out: *mut i64) -> Status {
    let (status, value) = TEMP.with(Cell::get);
    unsafe { *out = value };
    status
}

fn smi_with(temp: Option<TempFn>, gpus: usize) -> &'static Smi {
    let mut smi = super::super::tests::fake_smi();
    smi.temp = temp;
    smi.gpus = (0..gpus).map(|i| (i as u64, i as Handle)).collect();
    Box::leak(Box::new(smi))
}

#[test]
fn amd_raw_reads_a_value_through_the_resolved_function() {
    TEMP.with(|t| t.set((SUCCESS, 71)));
    let raw = AmdRaw {
        smi: smi_with(Some(f_temp), 1),
        f: f_temp,
        h: std::ptr::null_mut(),
    };
    assert_eq!(raw.metric(CURRENT).unwrap(), 71);
}

#[test]
fn a_failed_temperature_call_says_amd_smis_text_and_status() {
    TEMP.with(|t| t.set((2, 0)));
    let why = AmdHeat::new(smi_with(Some(f_temp), 1), 0).err().unwrap();
    assert_eq!(
        format!("{why:#}"),
        "hotspot critical limit: amdsmi_get_temp_metric: fake failure (amd-smi status 2)"
    );
}

#[test]
fn a_gpu_index_amd_smi_does_not_list_is_refused() {
    let why = AmdHeat::new(smi_with(Some(f_temp), 2), 2).err().unwrap();
    assert_eq!(why.to_string(), "no AMD GPU 2: amd-smi lists 2");
}

#[test]
fn a_library_without_the_temperature_symbol_is_refused() {
    let why = AmdHeat::new(smi_with(None, 1), 0).err().unwrap();
    assert_eq!(why.to_string(), "libamd_smi has no amdsmi_get_temp_metric");
}

#[test]
fn a_heat_source_opens_through_the_resolved_function() {
    TEMP.with(|t| t.set((SUCCESS, 100)));
    let h = AmdHeat::new(smi_with(Some(f_temp), 1), 0).unwrap();
    assert_eq!(h.temperature().unwrap(), 100);
}
