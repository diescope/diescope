use super::*;

/// The M1 Ultra's `voltage-states9`, MHz (macOS 26.6.2).
const M1_ULTRA_MHZ: [u32; 7] = [0, 389, 486, 648, 778, 972, 1296];

/// `testdata/m1ultra_fma.csv`: raw IOReport intervals on the
/// M1 Ultra at 100 ms: 2 s idle, `load fma 4` (full), `load fma 3 0.3` (30% duty),
/// then idle.
fn recorded() -> Vec<Interval> {
    let text = include_str!("../testdata/m1ultra_fma.csv");
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().unwrap().split(',').collect();
    assert_eq!(&header[..3], ["dt_ns", "gpu_mj", "OFF"]);
    lines
        .map(|l| {
            let v: Vec<i64> = l.split(',').map(|x| x.parse().unwrap()).collect();
            Interval {
                dt_ns: v[0] as u64,
                gpu_mj: (v[1] >= 0).then_some(v[1] as f64),
                energy_mj: None,
                residency: v[2..].iter().map(|&r| r as u64).collect(),
                ..Default::default()
            }
        })
        .collect()
}

#[test]
fn residency_runs_at_24_mhz() {
    let ivs = recorded();
    for iv in &ivs {
        let ticks: u64 = iv.residency.iter().sum();
        let rate = ticks as f64 / (iv.dt_ns as f64 / 1e9);
        assert!((rate / 24e6 - 1.0).abs() < 0.1, "{rate} ticks/s");
    }
    let ticks: u64 = ivs.iter().flat_map(|iv| &iv.residency).sum();
    let secs = ivs.iter().map(|iv| iv.dt_ns).sum::<u64>() as f64 / 1e9;
    assert!((ticks as f64 / secs / 24e6 - 1.0).abs() < 0.01);
}

#[test]
fn idle_load_and_duty_read_true() {
    let r: Vec<Reading> = recorded().iter().map(|iv| decode(iv).unwrap()).collect();
    let idle = &r[..13];
    assert!(idle.iter().all(|x| x.util_pct < 10.0));
    assert!(idle.iter().filter(|x| x.util_pct == 0.0).count() >= 10);
    let full = &r[14..48];
    assert!(full.iter().all(|x| x.util_pct == 100.0));
    let duty = &r[50..73];
    let mean = duty.iter().map(|x| x.util_pct).sum::<f64>() / duty.len() as f64;
    assert!((20.0..40.0).contains(&mean), "{mean}");
}

#[test]
fn residency_stays_in_the_table() {
    for iv in recorded() {
        assert_eq!(iv.residency.len(), 16);
        assert!(iv.residency[M1_ULTRA_MHZ.len()..].iter().all(|&r| r == 0));
    }
}

#[test]
fn past_table_counts_for_util() {
    let iv = Interval {
        dt_ns: 100_000_000,
        residency: vec![1_200_000, 600_000, 0, 0, 0, 0, 0, 0, 600_000],
        gpu_mj: Some(2000.0),
        energy_mj: None,
        ..Default::default()
    };
    let r = decode(&iv).unwrap();
    assert_eq!(r.util_pct, 50.0);
}

#[test]
fn an_empty_interval_is_none() {
    let iv = Interval {
        dt_ns: 0,
        residency: vec![0; 16],
        gpu_mj: None,
        energy_mj: None,
        ..Default::default()
    };
    assert_eq!(decode(&iv), None);
}

fn table(pairs: &[(u32, u32)]) -> Vec<u8> {
    pairs
        .iter()
        .flat_map(|&(f, mv)| [f.to_le_bytes(), mv.to_le_bytes()].concat())
        .collect()
}

#[test]
fn tables_decode_in_hz_or_khz() {
    let hz: Vec<(u32, u32)> = M1_ULTRA_MHZ.iter().map(|&m| (m * 1_000_000, 900)).collect();
    assert_eq!(
        freq_table_mhz(&table(&[
            (0, 400),
            (388_800_000, 631),
            (1_296_000_000, 912)
        ])),
        Some(vec![0, 388, 1296])
    );
    assert_eq!(freq_table_mhz(&table(&hz)), Some(M1_ULTRA_MHZ.to_vec()));
    assert_eq!(
        freq_table_mhz(&table(&[(0, 125), (338_000, 610), (1_578_000, 1040)])),
        Some(vec![0, 338, 1578])
    );
}

#[test]
fn other_tables_are_refused() {
    let t = table(&[(109_226, 556), (67_423, 615), (49_201, 675), (31_751, 875)]);
    assert_eq!(freq_table_mhz(&t), None);
    assert_eq!(freq_table_mhz(&table(&[(0, 0), (0, 0)])), None);
    assert_eq!(freq_table_mhz(&table(&[(1_000_000_000, 900)])), None);
    assert_eq!(freq_table_mhz(&[]), None);
}

#[test]
fn energy_scales_by_its_unit() {
    assert_eq!(energy_mj(4300, "mJ"), Some(4300.0));
    assert_eq!(energy_mj(4_300_000, "uJ"), Some(4300.0));
    assert_eq!(energy_mj(4_300_000, "µJ"), Some(4300.0));
    assert_eq!(energy_mj(4_300_000_000, "nJ"), Some(4300.0));
    assert_eq!(energy_mj(4300, "J"), None);
    assert_eq!(energy_mj(4300, ""), None);
}

#[test]
fn a_second_gpuph_adds_or_fails() {
    let mut total = Vec::new();
    add_residency(&mut total, &[10, 0, 5]).unwrap();
    add_residency(&mut total, &[2, 3, 0]).unwrap();
    assert_eq!(total, [12, 3, 5]);
    assert!(add_residency(&mut total, &[1, 1]).is_err());
    assert_eq!(total, [12, 3, 5]);
}

#[test]
fn gpu_energy_channels_by_chip() {
    assert!(is_gpu_energy("GPU"));
    assert!(is_gpu_energy("GPU0_0"));
    assert!(!is_gpu_energy("GPU SRAM"));
    assert!(!is_gpu_energy("GPU SRAM0_0"));
    assert!(!is_gpu_energy("GPU Energy"));
}

#[test]
fn gpuph_vanishing_after_open_is_an_error() {
    let with = Interval {
        dt_ns: 1,
        residency: vec![5, 5],
        gpu_mj: None,
        energy_mj: None,
        ..Default::default()
    };
    let without = Interval {
        residency: Vec::new(),
        gpu_mj: Some(3.0),
        energy_mj: None,
        ..with.clone()
    };
    assert_eq!(checked(with.clone()), Ok(with));
    assert!(checked(without).unwrap_err().contains("GPU Stats / GPUPH"));
}

/// The recording as spans on one clock, back to back from 1 s.
fn spans() -> Vec<Span> {
    let mut t = 1_000_000_000;
    recorded()
        .iter()
        .map(|iv| {
            t += iv.dt_ns;
            span(iv, &M1_ULTRA_MHZ, t - iv.dt_ns, t)
        })
        .collect()
}

#[test]
fn window_clock_weights_ticks() {
    let all = spans();
    let (start, end) = (all[0].start_ns, all[all.len() - 1].end_ns);
    let (mut weighted, mut ticks) = (0.0, 0u64);
    for iv in recorded() {
        for (state, &r) in iv.residency.iter().enumerate().skip(1) {
            weighted += f64::from(M1_ULTRA_MHZ[state.min(6)]) * r as f64;
            ticks += r;
        }
    }
    let m = means_over(&all, start, end).unwrap();
    assert!((m.clock_mhz.unwrap() - weighted / ticks as f64).abs() < 1e-6);
    assert!((m.clock_mhz.unwrap() - 1234.5).abs() < 0.1);
}

#[test]
fn full_load_window_reads_true() {
    let all = spans();
    let m = means_over(&all, all[20].start_ns, all[40].end_ns).unwrap();
    assert_eq!(m.clock_mhz, Some(1296.0));
    assert!((42.0..45.0).contains(&m.power_w.unwrap()));
}

#[test]
fn idle_window_has_no_clock() {
    let all = spans();
    let m = means_over(&all, all[0].start_ns, all[3].end_ns).unwrap();
    assert_eq!(m.clock_mhz, None);
    assert!(m.power_w.is_some());
}

fn flat(start_ns: u64, end_ns: u64, mhz: f64, mj: Option<f64>) -> Span {
    Span {
        start_ns,
        end_ns,
        mhz_ticks: mhz * 10.0,
        covered: 10,
        powered: 10,
        gpu_mj: mj,
        energy_mj: None,
    }
}

#[test]
fn a_straddling_span_is_shared() {
    let (a, b) = (
        flat(0, 100, 1000.0, Some(1000.0)),
        flat(100, 200, 400.0, None),
    );
    let m = means_over(&[a, b], 50, 100).unwrap();
    assert_eq!(m.clock_mhz, Some(1000.0));
    assert_eq!(m.power_w, Some(500.0 / 1e3 / 50e-9));
    assert_eq!(means_over(&[a, b], 200, 300), None);
    let both = means_over(&[a, b], 50, 200).unwrap();
    let want = (1000.0 * 5.0 + 400.0 * 10.0) / 15.0;
    assert!((both.clock_mhz.unwrap() - want).abs() < 1e-9);
}

#[test]
fn no_energy_leaves_out_power() {
    let spans = [flat(0, 100, 900.0, Some(10.0)), flat(100, 200, 900.0, None)];
    let m = means_over(&spans, 0, 200).unwrap();
    assert_eq!((m.clock_mhz, m.power_w), (Some(900.0), None));
}

#[test]
fn power_is_energy_over_time() {
    let iv = Interval {
        dt_ns: 100_000_000,
        residency: vec![0, 10],
        gpu_mj: Some(2000.0),
        energy_mj: None,
        ..Default::default()
    };
    let s = span(&iv, &M1_ULTRA_MHZ, 0, 100_000_000);
    assert_eq!(
        means_over(&[s], 0, 100_000_000).unwrap().power_w,
        Some(20.0)
    );
}

#[test]
fn a_gap_between_spans_is_not_averaged_in() {
    let ms = 1_000_000;
    let (a, b) = (
        flat(0, 100 * ms, 900.0, Some(2000.0)),
        flat(200 * ms, 300 * ms, 900.0, Some(2000.0)),
    );
    let m = means_over(&[a, b], 0, 300 * ms).unwrap();
    assert!((m.power_w.unwrap() - 20.0).abs() < 1e-9);
}

/// The capture's channel lines and delta rows, as `(name, unit, value)` per row of one
/// second: the unit comes from the channel line, the value from the delta row.
fn capture_rows() -> Vec<Vec<(String, String, i64)>> {
    let channels = include_str!("../testdata/m4max27_energy_channels.txt");
    let unit = |name: &str| {
        let line = channels
            .lines()
            .find(|l| l.split('\t').nth(2) == Some(name));
        let field = line.unwrap().split('\t').nth(4).unwrap();
        field.strip_prefix("unit=").unwrap().to_string()
    };
    let mut rows: Vec<Vec<(String, String, i64)>> = Vec::new();
    for line in include_str!("../testdata/m4max27_energy_deltas.txt").lines() {
        let f: Vec<&str> = line.split('\t').collect();
        let (k, name) = (f[0].parse::<usize>().unwrap(), f[2]);
        let value = f[5].strip_prefix("delta=").unwrap().parse().unwrap();
        rows.resize(rows.len().max(k), Vec::new());
        rows[k - 1].push((name.to_string(), unit(name), value));
    }
    rows
}

fn watts(mj: Option<f64>, secs: f64) -> f64 {
    mj.unwrap() / 1e3 / secs
}

/// `rows` as one-second intervals back to back from 0 on a clock of one second per
/// interval, read as `Interval` does from channels.
fn spans_of(rows: &[Vec<(String, String, i64)>]) -> Vec<Span> {
    spans_off(rows, &[])
}

/// `spans_of` with the GPU off (all residency in OFF) in the intervals `off` names.
fn spans_off(rows: &[Vec<(String, String, i64)>], off: &[usize]) -> Vec<Span> {
    let one = 1_000_000_000;
    let at = |i: usize| i as u64 * one;
    let spans = rows.iter().enumerate().map(|(i, r)| {
        let (gpu_mj, energy_mj) = gpu_energy_mj(r);
        let residency = if off.contains(&i) {
            vec![1, 0]
        } else {
            vec![0, 1]
        };
        let iv = Interval {
            dt_ns: one,
            residency,
            gpu_mj,
            energy_mj,
            ..Default::default()
        };
        span(&iv, &[0, 1296], at(i), at(i + 1))
    });
    spans.collect()
}

fn window_watts(rows: &[Vec<(String, String, i64)>]) -> Option<f64> {
    means_over(&spans_of(rows), 0, rows.len() as u64 * 1_000_000_000)?.power_w
}

#[test]
fn the_capture_reads_the_live_channel_not_the_dead_one() {
    let rows = capture_rows();
    assert_eq!(rows.len(), 15);
    let live = |r: &Vec<(String, String, i64)>| r.iter().find(|c| c.0 == "GPU Energy").unwrap().2;
    let dead = |r: &Vec<(String, String, i64)>| r.iter().find(|c| is_gpu_energy(&c.0)).unwrap().2;
    assert!(rows.iter().all(|r| dead(r) == 0 && live(r) > 4_000_000_000));
    for r in &rows {
        let want = live(r) as f64 / 1e9;
        let (gpu, energy) = gpu_energy_mj(r);
        assert_eq!(gpu, Some(0.0));
        assert!((watts(energy, 1.0) - want).abs() < 1e-9 * want);
    }
}

#[test]
fn the_capture_mean_power_is_the_deltas_mean() {
    let rows = capture_rows();
    let want: f64 = rows.iter().map(|r| r.last().unwrap().2 as f64).sum::<f64>() / 15.0 / 1e9;
    let got = window_watts(&rows).unwrap();
    assert!(
        (got - want).abs() < 1e-9 * want,
        "{got} W from the reader, {want} W from the deltas"
    );
    assert!((40.0..45.0).contains(&got));
}

fn chan(name: &str, unit: &str, value: i64) -> (String, String, i64) {
    (name.to_string(), unit.to_string(), value)
}

#[test]
fn the_channels_are_read_apart_by_name_and_unit() {
    let both = [
        chan("GPU", "mJ", 4300),
        chan("GPU SRAM", "mJ", 9),
        chan("GPU Energy", "nJ", 7_000_000),
    ];
    assert_eq!(gpu_energy_mj(&both), (Some(4300.0), Some(7.0)));
    let only = [chan("GPU", "mJ", 4300), chan("GPU SRAM", "mJ", 9)];
    assert_eq!(gpu_energy_mj(&only), (Some(4300.0), None));
    let m1 = [chan("GPU SRAM0_0", "mJ", 1), chan("GPU0_0", "mJ", 25_000)];
    assert_eq!(gpu_energy_mj(&m1), (Some(25_000.0), None));
    assert_eq!(gpu_energy_mj(&[]), (None, None));
    assert_eq!(gpu_energy_mj(&[chan("GPU SRAM", "mJ", 5)]), (None, None));
    let bad = [chan("GPU", "J", 5), chan("GPU Energy", "nJ", 5_000_000)];
    assert_eq!(gpu_energy_mj(&bad), (None, Some(5.0)));
}

#[test]
fn the_older_shape_keeps_the_mj_channel() {
    let older = vec![
        chan("GPU", "mJ", 25_000),
        chan("GPU Energy", "nJ", 7_000_000),
    ];
    assert_eq!(window_watts(&[older.clone(), older]), Some(25.0));
}

#[test]
fn a_missing_channel_is_none_and_a_flat_zero_stays_zero() {
    let none = vec![chan("GPU SRAM", "mJ", 5)];
    assert_eq!(window_watts(&[none.clone(), none]), None);
    let zero = vec![chan("GPU", "mJ", 0)];
    assert_eq!(window_watts(&[zero.clone(), zero]), Some(0.0));
    let both = vec![chan("GPU", "mJ", 0), chan("GPU Energy", "nJ", 0)];
    assert_eq!(window_watts(&[both.clone(), both.clone()]), Some(0.0));
    let some = vec![chan("GPU Energy", "nJ", 5_000_000_000)];
    assert_eq!(window_watts(&[some.clone(), none_for(&both)]), None);
    assert_eq!(window_watts(&[some.clone(), some]), Some(5.0));
}

fn none_for(row: &[(String, String, i64)]) -> Vec<(String, String, i64)> {
    row.iter().filter(|c| c.0 == "GPU").cloned().collect()
}

/// nJ are i64 from IOReport and f64 here: exact below 2^53 nJ (9e6 J), and a 60 s
/// interval at 42 W is 2.52e12 nJ.
#[test]
fn nj_keep_their_reading_over_a_minute_and_to_the_counters_width() {
    let minute = [chan("GPU Energy", "nJ", 2_520_000_000_000)];
    assert!((watts(gpu_energy_mj(&minute).1, 60.0) - 42.0).abs() < 1e-12);
    let edge = (1i64 << 53) - 1;
    let mj = energy_mj(edge, "nJ").unwrap();
    assert!((mj * 1e6 - edge as f64).abs() <= 1.0);
    let top = energy_mj(i64::MAX, "nJ").unwrap();
    assert!((top / (i64::MAX as f64 / 1e6) - 1.0).abs() < 1e-15);
}

/// `GPU` counts in delayed steps: 0, then two seconds' worth. Both channels total 84 J
/// over the two seconds, so the window reads 42 W on either. Switching per interval
/// would add `GPU Energy`'s first second to `GPU`'s second step and read 63 W.
#[test]
fn a_delayed_counter_is_not_counted_twice() {
    let row = |mj, nj| vec![chan("GPU", "mJ", mj), chan("GPU Energy", "nJ", nj)];
    let rows = [row(0, 42_000_000_000), row(84_000, 42_000_000_000)];
    let w = window_watts(&rows).unwrap();
    assert!((w - 42.0).abs() < 1e-9, "{w} W");
    let first = means_over(&spans_of(&rows), 0, 1_000_000_000).unwrap();
    assert!((first.power_w.unwrap() - 42.0).abs() < 1e-9);
}

fn window_of(spans: &[Span]) -> f64 {
    means_over(spans, 0, spans.len() as u64 * 1_000_000_000)
        .unwrap()
        .power_w
        .unwrap()
}

fn both(mj: i64, nj: i64) -> Vec<(String, String, i64)> {
    vec![chan("GPU", "mJ", mj), chan("GPU Energy", "nJ", nj)]
}

/// One `GPU` spike (84 J) among ten powered seconds where `GPU Energy` reads 42 W: power
/// is 42 W. Reading `GPU` for a window it is nonzero in at all would give 8.4 W.
#[test]
fn one_gpu_spike_in_a_live_energy_window_is_not_the_power() {
    let rows: Vec<_> = (0..10)
        .map(|i| both(if i == 4 { 84_000 } else { 0 }, 42_000_000_000))
        .collect();
    let w = window_of(&spans_of(&rows));
    assert!((w - 42.0).abs() < 1e-9, "{w} W");
}

/// The macOS 26 shape: `GPU` reads 42 W in the 2 powered seconds and 0 in the 8 off
/// ones, while `GPU Energy` reads 21 W when powered. Half of the 10 intervals is 5, but
/// `GPU` is above 0 in all the powered ones, so power is `GPU`'s 8.4 W; counting off
/// intervals would pick `GPU Energy` and read 4.2 W.
#[test]
fn a_gpu_live_while_powered_and_off_most_of_the_window_reads_gpu() {
    let rows: Vec<_> = (0..10)
        .map(|i| {
            if i < 2 {
                both(42_000, 21_000_000_000)
            } else {
                both(0, 0)
            }
        })
        .collect();
    let w = window_of(&spans_off(&rows, &[2, 3, 4, 5, 6, 7, 8, 9]));
    assert!((w - 8.4).abs() < 1e-9, "{w} W");
}

/// Exactly half of the powered intervals counts for `GPU` (2 of 4: 84 J over 4 s is
/// 21 W, where `GPU Energy` reads 10 W); fewer does not (1 of 4 reads `GPU Energy`).
#[test]
fn half_the_powered_intervals_is_enough_and_fewer_is_not() {
    let row = |mj| both(mj, 10_000_000_000);
    let half = [row(42_000), row(0), row(42_000), row(0)];
    assert!((window_of(&spans_of(&half)) - 21.0).abs() < 1e-9);
    let fewer = [row(84_000), row(0), row(0), row(0)];
    assert!((window_of(&spans_of(&fewer)) - 10.0).abs() < 1e-9);
}

/// No interval powered: `GPU Energy` is read where present, here 2.5 W from 5 J over
/// 2 s. Reading `GPU` because its total is above 0 would give 0.05 W.
#[test]
fn a_window_with_no_powered_interval_reads_gpu_energy() {
    let rows = [both(100, 5_000_000_000), both(0, 0)];
    let w = window_of(&spans_off(&rows, &[0, 1]));
    assert!((w - 2.5).abs() < 1e-12, "{w} W");
}

/// An idle window with one 9728552 mJ `GPU` spike over 10 s and `GPU Energy` at 1 J
/// total reads 0.1 W; `GPU` would read 972.8552 W.
#[test]
fn an_idle_gpu_spike_is_not_the_power() {
    let rows: Vec<_> = (0..10)
        .map(|i| both(if i == 3 { 9_728_552 } else { 0 }, 100_000_000))
        .collect();
    let w = window_of(&spans_off(&rows, &(0..10).collect::<Vec<_>>()));
    assert!((w - 0.1).abs() < 1e-12, "{w} W");
}

/// An idle window with only `GPU` present reads it: 3 J over 2 s is 1.5 W.
#[test]
fn an_idle_window_with_only_gpu_reads_gpu() {
    let rows = [vec![chan("GPU", "mJ", 3000)], vec![chan("GPU", "mJ", 0)]];
    let w = window_of(&spans_off(&rows, &[0, 1]));
    assert!((w - 1.5).abs() < 1e-12, "{w} W");
}

/// Rows of a DCS CSV (`dt_ns` first, then the bins) with its header.
fn dcs_csv(text: &str) -> (Vec<String>, Vec<Vec<u64>>) {
    let mut lines = text.lines();
    let head = lines
        .next()
        .unwrap()
        .split(',')
        .map(|h| h.trim().to_string());
    let rows = lines.map(|l| l.split(',').map(|x| x.parse().unwrap()).collect());
    (head.collect(), rows.collect())
}

/// `testdata/m4max_dcs_synthetic.csv`: hand-built bins, not a recording.
fn dcs_rows() -> Vec<Vec<u64>> {
    let (head, rows) = dcs_csv(include_str!("../testdata/m4max_dcs_synthetic.csv"));
    assert_eq!((head.len(), head[1].as_str()), (33, "32GB/s"));
    rows.iter().map(|r| r[1..].to_vec()).collect()
}

/// The first 20 intervals of the M4 Max's idle, `load copy` and llama generate probes,
/// each as (dt_ns, bins).
fn m4max_dcs() -> [Vec<(u64, Vec<u64>)>; 3] {
    let texts = [
        include_str!("../testdata/m4max_dcs_idle.csv"),
        include_str!("../testdata/m4max_dcs_copy.csv"),
        include_str!("../testdata/m4max_dcs_generate.csv"),
    ];
    texts.map(|t| {
        let (head, rows) = dcs_csv(t);
        assert_eq!(
            (head.len(), head[1].as_str(), head[32].as_str()),
            (33, "32GB/s", "1024GB/s")
        );
        rows.into_iter().map(|r| (r[0], r[1..].to_vec())).collect()
    })
}

fn mean_gbs(rows: &[(u64, Vec<u64>)]) -> f64 {
    let mut t = 0;
    let rows: Vec<TrafficRow> = (rows.iter())
        .map(|(dt, bins)| {
            t += dt;
            TrafficRow {
                start_ns: t - dt,
                end_ns: t,
                bins: bins.clone(),
            }
        })
        .collect();
    let (gbs, share) = traffic_over(&rows, 0, t).unwrap();
    assert_eq!(share, 1.0);
    gbs
}

#[test]
fn an_idle_histogram_reads_half_the_first_bin() {
    assert_eq!(dcs_gbs(&dcs_rows()[0]), Some(16.0));
}

#[test]
fn a_histogram_reads_its_midpoint_weighted_mean() {
    let rows = dcs_rows();
    assert!((dcs_gbs(&rows[10]).unwrap() - 422.4).abs() < 1e-9);
    assert_eq!(dcs_gbs(&rows[25]), Some(224.0));
}

#[test]
fn a_histogram_without_samples_reads_nothing() {
    assert_eq!(dcs_gbs(&[0; 32]), None);
    assert_eq!(dcs_gbs(&[]), None);
}

#[test]
fn a_histogram_reads_the_same_whatever_its_total() {
    let few = [0, 0, 1, 3];
    let many = [0, 0, 100, 300];
    assert_eq!(dcs_gbs(&few), dcs_gbs(&many));
}

fn row(start_ns: u64, end_ns: u64, bin: Option<usize>) -> TrafficRow {
    let mut bins = vec![0; 32];
    if let Some(b) = bin {
        bins[b] = 1;
    }
    TrafficRow {
        start_ns,
        end_ns,
        bins,
    }
}

#[test]
fn traffic_over_weights_each_interval_by_its_time_in_the_window() {
    let rows = [row(0, 100, Some(0)), row(100, 300, Some(1))];
    let (gbs, share) = traffic_over(&rows, 0, 300).unwrap();
    assert!((gbs - (16.0 * 100.0 + 48.0 * 200.0) / 300.0).abs() < 1e-9);
    assert_eq!(share, 1.0);
    assert_eq!(traffic_over(&rows, 50, 150), Some((32.0, 1.0)));
    assert_eq!(traffic_over(&rows, 300, 400), None);
    assert_eq!(traffic_over(&[], 0, 10), None);
}

#[test]
fn intervals_with_no_samples_count_as_missing_not_as_zero() {
    let empty = row(100, 300, None);
    let absent = TrafficRow {
        start_ns: 300,
        end_ns: 400,
        bins: Vec::new(),
    };
    let rows = [row(0, 100, Some(0)), empty, absent];
    assert_eq!(traffic_over(&rows, 0, 400), Some((16.0, 0.25)));
}

#[test]
fn the_m4_max_idle_reads_the_lowest_bin_s_midpoint() {
    let [idle, ..] = m4max_dcs();
    assert!(idle.iter().all(|(_, b)| b[0] == b.iter().sum::<u64>()));
    assert_eq!(mean_gbs(&idle), 16.0);
}

#[test]
fn the_m4_max_copy_reads_its_recorded_mean() {
    let [_, copy, _] = m4max_dcs();
    assert!((mean_gbs(&copy) - 432.1).abs() < 0.1, "{}", mean_gbs(&copy));
}

#[test]
fn the_m4_max_generate_reads_a_spread_of_bins() {
    let [_, _, generate] = m4max_dcs();
    assert!((mean_gbs(&generate) - 372.4).abs() < 0.1);
    let totals: Vec<u64> = generate.iter().map(|(_, b)| b.iter().sum()).collect();
    assert!(totals.iter().min() != totals.iter().max());
}
