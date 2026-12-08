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
        let r = if metric == CURRENT {
            self.current
        } else {
            self.limit
        };
        r.map_err(|e| anyhow!(e))
    }
}

fn heat(current: i64, limit: i64) -> AmdHeat<Sensor<Replay>> {
    AmdHeat::with(Sensor::new(Replay::of(current, limit)), "gfx942").unwrap()
}

#[test]
fn the_sensor_asks_amd_smi_for_the_current_and_critical_metrics() {
    let h = heat(60, 105);
    assert_eq!(h.temperature().unwrap(), 60);
    assert_eq!(*h.sensor.raw.calls.borrow(), [CRITICAL, CURRENT]);
    assert_eq!(h.cite(), "hotspot limit 105 °C from amd-smi CRITICAL");
}

#[test]
fn a_load_stops_within_5_degrees_of_the_limit() {
    assert_eq!(
        heat(100, 105).stop_reason().unwrap().as_deref(),
        Some("the GPU reached 100 °C, near its 105 °C hotspot limit from amd-smi CRITICAL")
    );
    assert_eq!(heat(99, 105).stop_reason().unwrap(), None);
}

#[test]
fn a_failed_limit_read_with_no_table_refuses_naming_every_metric_and_amd_smis_text() {
    let raw = Replay {
        limit: Err("amdsmi_get_temp_metric: not supported (amd-smi status 2)"),
        ..Replay::of(60, 0)
    };
    let why = AmdHeat::with(Sensor::new(raw), "none").err().unwrap();
    assert_eq!(
        format!("{why:#}"),
        "no hotspot limit from amd-smi or the table: hotspot limit not found in amd-smi; tried \
         critical: amdsmi_get_temp_metric: not supported (amd-smi status 2); \
         emergency: amdsmi_get_temp_metric: not supported (amd-smi status 2); \
         max: amdsmi_get_temp_metric: not supported (amd-smi status 2)"
    );
}

#[test]
fn a_failed_temperature_read_is_an_error_not_permission_to_continue() {
    let raw = Replay {
        current: Err("amdsmi_get_temp_metric: not supported (amd-smi status 2)"),
        ..Replay::of(0, 105)
    };
    let h = AmdHeat::with(Sensor::new(raw), "none").unwrap();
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
    let why = AmdHeat::with(Sensor::new(raw), "none").err().unwrap();
    assert!(format!("{why:#}").starts_with("no hotspot limit from amd-smi or the table"));
}

#[test]
fn a_limit_that_cannot_hold_the_start_margin_is_refused_naming_the_input() {
    for limit in [1, 9, 10] {
        let e = AmdHeat::with(Sensor::new(Replay::of(5, limit)), "gfx942")
            .err()
            .unwrap();
        assert_eq!(
            e.to_string(),
            format!(
                "hotspot limit {limit} °C from amd-smi CRITICAL leaves no room \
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
    let why = AmdHeat::new(smi_with(Some(f_temp), 1), 0, "none")
        .err()
        .unwrap();
    assert_eq!(
        format!("{why:#}"),
        "no hotspot limit from amd-smi or the table: hotspot limit not found in amd-smi; tried \
         critical: amdsmi_get_temp_metric: fake failure (amd-smi status 2); \
         emergency: amdsmi_get_temp_metric: fake failure (amd-smi status 2); \
         max: amdsmi_get_temp_metric: fake failure (amd-smi status 2)"
    );
}

#[test]
fn a_gpu_index_amd_smi_does_not_list_is_refused() {
    let why = AmdHeat::new(smi_with(Some(f_temp), 2), 2, "none")
        .err()
        .unwrap();
    assert_eq!(why.to_string(), "no AMD GPU 2: amd-smi lists 2");
}

#[test]
fn a_library_without_the_temperature_symbol_is_refused() {
    let why = AmdHeat::new(smi_with(None, 1), 0, "none").err().unwrap();
    assert_eq!(why.to_string(), "libamd_smi has no amdsmi_get_temp_metric");
}

#[test]
fn a_heat_source_opens_through_the_resolved_function() {
    TEMP.with(|t| t.set((SUCCESS, 100)));
    let h = AmdHeat::new(smi_with(Some(f_temp), 1), 0, "gfx942").unwrap();
    assert_eq!(h.temperature().unwrap(), 100);
}

const MI300X: &str = include_str!("testdata/amdsmi-temp-mi300x.txt");

/// Replays the hotspot rows of the MI300X capture for `gpu`.
struct Recorded(Vec<(u32, i64, i64)>);

fn recorded(gpu: &str) -> Recorded {
    let rows = MI300X.lines().filter_map(|l| {
        let f: Vec<&str> = l.split(' ').collect();
        (f.len() == 5 && f[0] == gpu && f[1] == "1").then(|| {
            let n = |i: usize| f[i].parse::<i64>().unwrap();
            (n(2) as u32, n(3), n(4))
        })
    });
    Recorded(rows.collect())
}

impl Raw for Recorded {
    fn metric(&self, metric: u32) -> Result<i64> {
        let &(_, status, v) = self.0.iter().find(|r| r.0 == metric).unwrap();
        anyhow::ensure!(status == 0, "amd-smi status {status}");
        Ok(v)
    }
}

#[test]
fn the_mi300x_reads_a_temperature_and_a_zero_critical_limit_that_is_not_found() {
    let s = Sensor::new(recorded("0"));
    assert_eq!(s.current().unwrap(), 43);
    let why = s.limit().unwrap_err().to_string();
    assert!(
        why.starts_with("hotspot limit not found in amd-smi; tried critical: "),
        "{why}"
    );
    assert!(why.contains("read 0 °C"), "{why}");
}

/// The MI300X as recorded: the temperature reads, critical and emergency read 0 with
/// success, and the other limit metrics are unsupported; `max` replaces the last.
struct Mi300x {
    current: i64,
    max: Option<i64>,
}

impl Raw for Mi300x {
    fn metric(&self, metric: u32) -> Result<i64> {
        match (metric, self.max) {
            (CURRENT, _) => Ok(self.current),
            (CRITICAL | EMERGENCY, _) => Ok(0),
            (MAX, Some(c)) => Ok(c),
            _ => Err(anyhow!("amd-smi status 2")),
        }
    }
}

fn box_heat(current: i64, max: Option<i64>) -> AmdHeat<Sensor<Mi300x>> {
    AmdHeat::with(Sensor::new(Mi300x { current, max }), "gfx942").unwrap()
}

const FROM_TABLE: &str = "from table; amd-smi reports none on this VF";

#[test]
fn a_zero_critical_limit_proceeds_on_the_table_limit_of_100() {
    let h = box_heat(39, None);
    assert_eq!(table_limit("gfx942"), Some(100));
    assert_eq!(h.cite(), format!("hotspot limit 100 °C {FROM_TABLE}"));
    assert_eq!(h.temperature().unwrap(), 39);
    assert_eq!(h.stop_reason().unwrap(), None);
    assert!(h.wait_cool().unwrap().is_none());
}

#[test]
fn a_reading_at_the_table_stop_threshold_stops_the_load_citing_the_table() {
    assert_eq!(
        box_heat(95, None).stop_reason().unwrap().as_deref(),
        Some(format!("the GPU reached 95 °C, near its 100 °C hotspot limit {FROM_TABLE}").as_str())
    );
    assert_eq!(box_heat(94, None).stop_reason().unwrap(), None);
}

#[test]
fn a_gpu_too_hot_to_start_says_which_limit_and_source_it_waited_on() {
    let mut pauses = 0;
    let why = box_heat(95, None).wait_cool_by(|| pauses += 1).unwrap();
    assert_eq!(pauses, 60);
    assert_eq!(
        why.as_deref(),
        Some(
            format!(
                "GPU at 95 °C after 60 s; needed 90 °C or less; hotspot limit 100 °C {FROM_TABLE}"
            )
            .as_str()
        )
    );
}

#[test]
fn a_zero_temperature_errors_through_the_stop_and_cooldown_checks() {
    let h = box_heat(0, None);
    for why in [h.stop_reason().unwrap_err(), h.wait_cool().unwrap_err()] {
        assert_eq!(
            why.to_string(),
            "hotspot temperature: amd-smi read 0 °C, which is not a plausible reading"
        );
    }
}

#[test]
fn a_max_limit_that_reads_is_chosen_over_the_table_and_named() {
    let h = box_heat(95, Some(120));
    assert_eq!(h.cite(), "hotspot limit 120 °C from amd-smi MAX");
    assert_eq!(h.stop_reason().unwrap(), None);
    assert_eq!(
        box_heat(115, Some(120)).stop_reason().unwrap().as_deref(),
        Some("the GPU reached 115 °C, near its 120 °C hotspot limit from amd-smi MAX")
    );
}

#[test]
fn a_zero_critical_limit_with_no_table_limit_refuses() {
    let why = AmdHeat::with(Sensor::new(recorded("0")), "none")
        .err()
        .unwrap();
    assert!(format!("{why:#}").starts_with("no hotspot limit from amd-smi or the table"));
}

#[test]
fn a_later_metric_gives_the_limit_when_critical_reads_zero() {
    struct Emergency;
    impl Raw for Emergency {
        fn metric(&self, metric: u32) -> Result<i64> {
            Ok(match metric {
                EMERGENCY => 110,
                _ => 0,
            })
        }
    }
    assert_eq!(
        Sensor::new(Emergency).limit().unwrap(),
        (110, Source::Smi("emergency"))
    );
}

#[test]
fn a_zero_current_reading_still_refuses_with_a_limit_from_the_table() {
    let why = Sensor::new(Replay::of(0, 0)).current().unwrap_err();
    assert!(why.to_string().contains("not a plausible reading"));
}

/// The capture's hotspot rows for `gpu`, with the temperature `now` in place of the one
/// the capture read.
fn recorded_at(gpu: &str, now: i64) -> Recorded {
    let mut r = recorded(gpu);
    r.0.iter_mut()
        .filter(|row| row.0 == CURRENT)
        .for_each(|row| row.2 = now);
    r
}

fn captured_heat(gpu: &str, now: i64) -> AmdHeat<Sensor<Recorded>> {
    AmdHeat::with(Sensor::new(recorded_at(gpu, now)), "gfx942").unwrap()
}

#[test]
fn both_recorded_gpus_continue_on_the_table_limit_at_their_recorded_temperatures() {
    for (gpu, now) in [("0", 43), ("1", 39)] {
        let h = AmdHeat::with(Sensor::new(recorded(gpu)), "gfx942").unwrap();
        assert_eq!(
            h.cite(),
            format!("hotspot limit 100 °C {FROM_TABLE}"),
            "{gpu}"
        );
        assert_eq!(h.temperature().unwrap(), now, "{gpu}");
        assert_eq!(h.stop_reason().unwrap(), None, "{gpu}");
        assert!(h.wait_cool().unwrap().is_none(), "{gpu}");
    }
}

#[test]
fn the_recorded_gpu_at_95_stops_the_load_and_never_cools_to_start_within_the_wait() {
    let h = captured_heat("0", 95);
    assert_eq!(
        h.stop_reason().unwrap().as_deref(),
        Some(format!("the GPU reached 95 °C, near its 100 °C hotspot limit {FROM_TABLE}").as_str())
    );
    let mut pauses = 0;
    let why = h.wait_cool_by(|| pauses += 1).unwrap();
    assert_eq!(pauses, 60);
    assert_eq!(
        why.as_deref(),
        Some(
            format!(
                "GPU at 95 °C after 60 s; needed 90 °C or less; hotspot limit 100 °C {FROM_TABLE}"
            )
            .as_str()
        )
    );
}

#[test]
fn the_recorded_gpu_at_94_continues_and_at_90_starts_a_load() {
    assert_eq!(captured_heat("0", 94).stop_reason().unwrap(), None);
    assert!(captured_heat("0", 90).wait_cool().unwrap().is_none());
}
