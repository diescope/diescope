use super::*;

type Fates = Vec<(u64, Option<Why>)>;

fn why_of(slug: Option<&str>) -> Option<Why> {
    [
        Why::Outside,
        Why::Partial,
        Why::Incomplete,
        Why::Missing,
        Why::NoIoreport,
    ]
    .into_iter()
    .find(|w| Some(w.slug()) == slug)
}

#[allow(clippy::too_many_arguments)]
fn samples(
    bins: &[Bin],
    counters: &[Counter],
    slots: &[Slot],
    n_units: usize,
    trace_start_ns: u64,
    interval_ns: u64,
    powered: &[Powered],
    window: (u64, u64),
) -> (Vec<Sample>, Dropped, Fates) {
    let a = analyze(
        bins,
        counters,
        slots,
        n_units,
        trace_start_ns,
        interval_ns,
        powered,
        window,
    )
    .unwrap();
    let mut fates: Fates = Vec::new();
    for r in &a.rows {
        let offset = r.start_ns - trace_start_ns;
        if fates.last().is_none_or(|f| f.0 != offset) {
            fates.push((offset, why_of(r.left_out)));
        }
    }
    (a.samples, a.dropped, fates)
}
use crate::collect::apple::xctrace_parse::{self, Kind};

const ULTRA: &str = "Apple M1 Ultra";
const MS: u64 = 1_000_000;
const S: u64 = 1_000_000_000;

fn names(ns: &[&str]) -> Vec<String> {
    ns.iter().map(std::string::ToString::to_string).collect()
}

fn counter(id: u32, name: &str) -> Counter {
    Counter {
        id,
        name: name.into(),
        kind: Kind::Percentage,
        rings: 8,
        weighted: true,
    }
}

fn bin(start_ns: u64, counter: u32, mean: f64) -> Bin {
    Bin {
        start_ns,
        counter,
        mean,
        samples: 10,
        incomplete: 0,
        rows: 80,
    }
}

fn powered_for(start: u64, len: u64, fraction: f64) -> [Powered; 1] {
    [Powered {
        start_ns: start,
        end_ns: start + len,
        fraction,
    }]
}

/// The counters the M1 Ultra's profile 4 exports (`gpu-counter-info` of the recorded
/// capture): F32 and F16, no integer pipes, no L1.
const ULTRA_COUNTERS: &[&str] = &[
    "ALU Utilization",
    "F32 Utilization",
    "F16 Utilization",
    "Texture Sample Utilization",
    "Texture Filtering Utilization",
    "Texture Cache Utilization",
    "Texture Write Utilization",
    "Buffer Load Utilization",
    "Buffer Store Utilization",
    "Threadgroup/Imageblock Load Utilization",
    "Threadgroup/Imageblock Store Utilization",
    "Fragment Input Interpolation Utilization",
    "GPU Last Level Cache Utilization",
    "GPU Read Bandwidth",
    "GPU Write Bandwidth",
    "MMU Utilization",
];

#[test]
fn only_checked_units_make_die_util() {
    let ns = names(ULTRA_COUNTERS);
    let (l, slots) = layout_for(&ns, Some("G13X"), Some(ULTRA), None).unwrap();
    assert_eq!(l.chip_units, ["FP32+FP16"]);
    assert_eq!(l.unit_slugs, ["fp32_fp16"]);
    assert_eq!(l.class(0), catalog::UnitClass::Compute);
    assert_eq!(l.key("FP32+FP16"), "fp32_fp16");
    assert_eq!(&l.diagnostics[..2], ["FP32", "FP16"]);
    assert_eq!(
        (l.key("FP32"), l.key("FP16")),
        ("fp32".into(), "fp16".into())
    );
    assert_eq!(l.diagnostic_recipes[0], Recipe::Metric("F32 Utilization"));
    assert_eq!(slots[1], Slot::Counter("F32 Utilization"));
    assert_eq!(slots.len(), l.len());
    assert_eq!(
        l.unit_info[0].recipe,
        Some(Recipe::SumOf("F32 Utilization", "F16 Utilization"))
    );
    assert_eq!(l.unit_info[0].note, Some(FP32_FP16.note));
    assert_eq!(slots[0], Slot::SumOf("F32 Utilization", "F16 Utilization"));
    assert!(l.diagnostic_definitions[1].contains("The FP16 part of FP32+FP16"));
    assert_eq!(table_key(&l, Some("G13X"), Some(ULTRA)), "xctrace:m1-ultra");
    for (family, chip) in [
        (Some("G13X"), Some("Apple M1 Max")),
        (None, Some(ULTRA)),
        (Some("G13X"), None),
        (Some("G16X"), Some(ULTRA)),
    ] {
        let (l, slots) = layout_for(&ns, family, chip, None).unwrap();
        assert_eq!(l.chip_units, ["FP32"], "{family:?} {chip:?}");
        assert_eq!(l.unit_slugs, ["fp32"]);
        assert_eq!(table_key(&l, family, chip), "xctrace");
        let note = l.unit_info[0].note.unwrap();
        assert!(
            note.contains("does not establish peak throughput"),
            "{note}"
        );
        assert_eq!(slots[0], Slot::Counter("F32 Utilization"));
        assert_eq!(
            l.unit_info[0].recipe,
            Some(Recipe::Metric("F32 Utilization"))
        );
        assert!(l.unit_info[0]
            .note
            .unwrap()
            .contains("FP16 isn't counted on this chip."));
    }
    let (l, slots) = layout_for(&ns, None, None, None).unwrap();
    assert_eq!(
        l.diagnostics,
        [
            "FP16",
            "ALU",
            "Buffer load",
            "Buffer store",
            "Threadgroup load",
            "Threadgroup store",
            "Last level cache busy",
            "MMU busy",
            "GPU powered"
        ]
    );
    assert_eq!(l.diagnostics.len(), l.diagnostic_definitions.len());
    assert_eq!(l.diagnostics.len(), l.diagnostic_recipes.len());
    assert_eq!(slots.len(), l.len());
    assert_eq!(slots.last(), Some(&Slot::Powered));
}

#[test]
fn an_m4_max_unit_is_fp32_alone() {
    let m4 = names(&[
        "F32 Utilization",
        "F16 Utilization",
        "Integer and Conditional Utilization",
        "Integer and Complex Utilization",
        "L1 Cache Utilization",
        "Last Level Cache Utilization",
    ]);
    let (l, _) = layout_for(&m4, Some("G16X"), Some("Apple M4 Max"), None).unwrap();
    assert_eq!(l.chip_units, ["FP32"]);
    assert_eq!(l.unit_slugs, ["fp32"]);
    assert_eq!(
        l.diagnostics,
        [
            "FP16",
            "Integer and conditional",
            "Integer and complex",
            "L1 busy",
            "Last level cache busy",
            "GPU powered"
        ]
    );
    assert_eq!(table_key(&l, Some("G16X"), Some("Apple M4 Max")), "xctrace");
}

#[test]
fn a_chip_without_f32_has_no_layout() {
    let f16 = names(&["F16 Utilization"]);
    assert!(layout_for(&f16, Some("G13X"), Some(ULTRA), None).is_none());
    let (l, _) = layout_for(
        &names(&["F32 Utilization"]),
        Some("G13X"),
        Some(ULTRA),
        None,
    )
    .unwrap();
    assert_eq!(l.chip_units, ["FP32"]);
    assert!(l.unit_info[0]
        .note
        .unwrap()
        .contains("FP16 isn't counted on this chip."));
    assert!(CHIP_LABEL.starts_with("xctrace") && CHIP_LABEL.contains("experimental"));
}

#[test]
fn limiters_sit_beside_utilizations_and_change_no_number() {
    use crate::metrics::summarize;
    let with = names(&[
        "F32 Utilization",
        "F32 Limiter",
        "F16 Utilization",
        "F16 Limiter",
        "Integer and Complex Utilization",
        "MMU Limiter",
        "MMU Utilization",
        "GPU Last Level Cache Utilization",
    ]);
    let without: Vec<String> = with
        .iter()
        .filter(|n| !n.contains("Limiter"))
        .cloned()
        .collect();
    let (l, slots) = layout_for(&with, Some("G16X"), Some("Apple M4 Max"), None).unwrap();
    let (l0, slots0) = layout_for(&without, Some("G16X"), Some("Apple M4 Max"), None).unwrap();
    assert_eq!(l.chip_units, ["FP32"]);
    assert_eq!(
        l.diagnostics,
        [
            "FP16",
            "Integer and complex",
            "Last level cache busy",
            "MMU busy",
            "FP32 limiter",
            "FP16 limiter",
            "MMU limiter",
            "GPU powered"
        ]
    );
    assert_eq!(l.diagnostic_recipes.len(), l.diagnostics.len());
    assert_eq!(l.diagnostic_definitions.len(), l.diagnostics.len());
    assert_eq!(l0.diagnostics.len() + 3, l.diagnostics.len());
    assert!(!l
        .diagnostics
        .iter()
        .any(|d| d.contains("Last level cache limiter")));
    let c = |n: &[String]| -> Vec<Counter> {
        (n.iter().enumerate())
            .map(|(i, name)| counter(i as u32 + 1, name))
            .collect()
    };
    let (cw, c0) = (c(&with), c(&without));
    let start = 1_000_000 * S;
    let mk = |cs: &[Counter]| -> Vec<Bin> {
        (0..4u64)
            .flat_map(|i| {
                cs.iter().map(move |k| {
                    let v = match k.name.as_str() {
                        "F32 Utilization" => 60.0 + i as f64,
                        "F32 Limiter" => 99.0,
                        _ => 10.0,
                    };
                    bin(i * 100 * MS, k.id, v)
                })
            })
            .collect()
    };
    let powered = powered_for(start, S, 0.5);
    let run = |l: &Layout, slots: &[Slot], cs: &[Counter]| {
        let (kept, d, _) = samples(
            &mk(cs),
            cs,
            slots,
            1,
            start,
            100 * MS,
            &powered,
            (start, start + S),
        );
        assert_eq!((kept.len(), d.total()), (4, 0));
        let sum = summarize(l, &kept, start, start + 400 * MS).unwrap();
        (kept, sum)
    };
    let (kw, sw) = run(&l, &slots, &cw);
    let (k0, s0) = run(&l0, &slots0, &c0);
    assert_eq!(sw.die_util, s0.die_util);
    assert_eq!(sw.units, s0.units);
    assert_eq!(sw.limiting, s0.limiting);
    let at = l.diagnostics.iter().position(|d| *d == "FP32 limiter");
    let shown = l.n_units() + at.unwrap();
    assert_eq!(kw[0].values[shown], 99.0 * 0.5);
    assert_eq!(k0[0].values.len() + 3, kw[0].values.len());
}

#[test]
fn a_summed_unit_adds_its_limiters() {
    let all = names(&[
        "F32 Utilization",
        "F32 Limiter",
        "F16 Utilization",
        "F16 Limiter",
    ]);
    let (l, slots) = layout_for(&all, Some("G13X"), Some(ULTRA), None).unwrap();
    assert_eq!(l.chip_units, ["FP32+FP16"]);
    assert_eq!(
        l.diagnostics,
        ["FP32", "FP16", "FP32+FP16 limiter", "GPU powered"]
    );
    assert!(slots.contains(&Slot::SumOf("F32 Limiter", "F16 Limiter")));
    assert_eq!(
        l.diagnostic_recipes[2],
        Recipe::SumOf("F32 Limiter", "F16 Limiter")
    );
    let half = names(&["F32 Utilization", "F32 Limiter", "F16 Utilization"]);
    let (l, _) = layout_for(&half, Some("G13X"), Some(ULTRA), None).unwrap();
    assert_eq!(l.diagnostics, ["FP32", "FP16", "GPU powered"]);
}

#[test]
fn bins_become_samples_weighted_by_powered_time_and_drops_are_counted() {
    let counters = [counter(1, "F32 Utilization"), counter(2, "F16 Utilization")];
    let slots = [
        Slot::Counter("F32 Utilization"),
        Slot::Counter("F16 Utilization"),
        Slot::Powered,
    ];
    let start = 1_000_000 * S;
    let mut incomplete = bin(300 * MS, 1, 30.0);
    incomplete.incomplete = 2;
    let bins = [
        bin(0, 1, 40.0),
        bin(0, 2, 10.0),
        bin(100 * MS, 1, 30.0),
        bin(100 * MS, 2, 0.0),
        bin(200 * MS, 1, 50.0),
        incomplete,
        bin(300 * MS, 2, 1.0),
        bin(400 * MS, 1, 1.0),
        bin(400 * MS, 2, 1.0),
        bin(500 * MS, 1, 1.0),
        bin(500 * MS, 2, 1.0),
    ];
    let powered = [
        Powered {
            start_ns: start,
            end_ns: start + 50 * MS,
            fraction: 0.0,
        },
        Powered {
            start_ns: start + 50 * MS,
            end_ns: start + 400 * MS,
            fraction: 1.0,
        },
    ];
    let bounds = (start, start + 550 * MS);
    let run = |n_units| {
        samples(
            &bins,
            &counters,
            &slots,
            n_units,
            start,
            100 * MS,
            &powered,
            bounds,
        )
    };
    let (s, d, _) = run(2);
    assert_eq!(s.len(), 2);
    assert_eq!((s[0].start_ns, s[0].end_ns), (start, start + 100 * MS));
    assert_eq!(s[0].values, [20.0, 5.0, 50.0]);
    assert_eq!(s[1].values, [30.0, 0.0, 100.0]);
    let want = Dropped {
        outside: 1,
        partial: 0,
        never_sent: 0,
        incomplete: 1,
        missing: 1,
        no_ioreport: 1,
    };
    assert_eq!(d, want);
    assert_eq!(d.total(), 4);
    let (s, d, _) = run(1);
    assert_eq!(s.len(), 3);
    assert_eq!((s[1].values[0], s[2].values[0]), (30.0, 50.0));
    assert_eq!(
        (d.missing, d.partial, d.incomplete, d.outside, d.no_ioreport),
        (0, 0, 1, 1, 1)
    );
}

#[test]
fn a_summed_unit_adds_both_counters_and_needs_both() {
    let counters = [counter(1, "F32 Utilization"), counter(2, "F16 Utilization")];
    let both = names(&["F32 Utilization", "F16 Utilization"]);
    let (layout, slots) = layout_for(&both, Some("G13X"), Some(ULTRA), None).unwrap();
    assert_eq!(slots.len(), layout.len());
    let start = 1_000_000 * S;
    let mut incomplete = bin(200 * MS, 2, 5.0);
    incomplete.incomplete = 1;
    let bins = [
        bin(0, 1, 57.0),
        bin(0, 2, 57.0),
        bin(100 * MS, 1, 0.0),
        bin(100 * MS, 2, 84.0),
        bin(200 * MS, 1, 10.0),
        incomplete,
        bin(300 * MS, 1, 10.0),
    ];
    let powered = [
        Powered {
            start_ns: start,
            end_ns: start + 100 * MS,
            fraction: 0.5,
        },
        Powered {
            start_ns: start + 100 * MS,
            end_ns: start + 400 * MS,
            fraction: 1.0,
        },
    ];
    let bounds = (start, start + 400 * MS);
    let (s, d, _) = samples(
        &bins,
        &counters,
        &slots,
        1,
        start,
        100 * MS,
        &powered,
        bounds,
    );
    assert_eq!(s.len(), 2);
    assert_eq!(s[0].values, [57.0, 28.5, 28.5, 50.0]);
    assert_eq!(s[1].values, [84.0, 0.0, 84.0, 100.0]);
    assert_eq!((d.incomplete, d.partial, d.missing), (1, 1, 0));
}

/// Recorded M1 Ultra bins (the sat16 and satmix captures: each bin's F32 and F16 means
/// and powered share) through the summed unit. On satmix each counter alone reads
/// about 28.5% and only their sum, 57.04, reaches the unit's reading; on sat16 FP16
/// alone carries it, 83.58.
#[test]
fn recorded_bins_sum_to_both_counters() {
    use crate::metrics::summarize;
    let counters = [counter(1, "F32 Utilization"), counter(2, "F16 Utilization")];
    let both = names(&["F32 Utilization", "F16 Utilization"]);
    let (layout, slots) = layout_for(&both, Some("G13X"), Some(ULTRA), None).unwrap();
    let start = 1_000_000 * S;
    for (case, want, alone) in [("sat16", 83.580, 83.6), ("satmix", 57.035, 28.6)] {
        let (mut bins, mut powered) = (Vec::new(), Vec::new());
        let rows = include_str!("../testdata/m1ultra_sat_bins.csv")
            .lines()
            .skip(1);
        let rows = rows.filter(|l| l.starts_with(&format!("{case},")));
        for (i, line) in rows.enumerate() {
            let v: Vec<f64> = line
                .split(',')
                .skip(1)
                .map(|x| x.parse().unwrap())
                .collect();
            let at = i as u64 * 100 * MS;
            bins.push(bin(at, 1, v[0]));
            bins.push(bin(at, 2, v[1]));
            powered.push(Powered {
                start_ns: start + at,
                end_ns: start + at + 100 * MS,
                fraction: v[2],
            });
        }
        let n = bins.len() as u64 / 2;
        let end = start + n * 100 * MS;
        let (s, d, _) = samples(
            &bins,
            &counters,
            &slots,
            1,
            start,
            100 * MS,
            &powered,
            (start, end),
        );
        assert_eq!((s.len() as u64, d.total()), (n, 0), "{case}");
        let mean = |i: usize| s.iter().map(|x| x.values[i]).sum::<f64>() / s.len() as f64;
        assert!((mean(0) - want).abs() < 0.01, "{case}: {}", mean(0));
        assert!(mean(1) <= alone && mean(2) <= alone, "{case}");
        assert!(s
            .iter()
            .all(|x| (x.values[0] - x.values[1] - x.values[2]).abs() < 1e-9));
        let sum = summarize(&layout, &s, start, end).unwrap();
        assert_eq!(sum.limiting, Some(0));
        assert!((sum.units[0].unwrap() - want).abs() < 0.01, "{case}");
    }
}

#[test]
fn the_recipe_json_names_both_counters() {
    use crate::run::recipe_json;
    assert_eq!(
        recipe_json(&FP32_FP16.recipe(None)),
        serde_json::json!({ "sum_of": ["F32 Utilization", "F16 Utilization"] })
    );
    assert_eq!(
        recipe_json(&FP32_ALONE.recipe(None)),
        serde_json::json!({ "metric": "F32 Utilization" })
    );
}

/// Bins from a recorded capture (`testdata/*_window_bins.csv`: `start_ns`, counter,
/// mean, samples, incomplete, rows).
fn recorded_bins(csv: &str) -> Vec<Bin> {
    csv.lines()
        .skip(1)
        .map(|l| {
            let f: Vec<&str> = l.split(',').collect();
            Bin {
                start_ns: f[0].parse().unwrap(),
                counter: f[1].parse().unwrap(),
                mean: f[2].parse().unwrap(),
                samples: f[3].parse().unwrap(),
                incomplete: f[4].parse().unwrap(),
                rows: f[5].parse().unwrap(),
            }
        })
        .collect()
}

/// The recorded bins kept for the F32 counter (`f32_id` in that capture, the whole GPU
/// powered) within the run `lo_bin..hi_bin` (bin numbers from the trace's start), as bin
/// numbers with the sample's value, and what was dropped.
fn kept_bins(
    csv: &str,
    f32_id: u32,
    (lo_bin, hi_bin): (u64, u64),
) -> (Vec<(u64, f64)>, Dropped, Fates) {
    let c = [counter(f32_id, "F32 Utilization")];
    let (_, slots) = layout_for(&names(&["F32 Utilization"]), None, None, None).unwrap();
    let start = 1_000_000 * S;
    let powered = powered_for(start, 1000 * S, 1.0);
    let (s, d, fates) = samples(
        &recorded_bins(csv),
        &c,
        &slots,
        1,
        start,
        100 * MS,
        &powered,
        (start + lo_bin * 100 * MS, start + hi_bin * 100 * MS),
    );
    let kept = s
        .iter()
        .map(|x| ((x.start_ns - start) / (100 * MS), x.values[0]))
        .collect();
    (kept, d, fates)
}

fn fate_of(fates: &Fates, bin: u64) -> Option<Why> {
    fates.iter().find(|f| f.0 == bin * 100 * MS).unwrap().1
}

/// The M1 Ultra's 10 s capture of a 16 s run, bins 99 to 123: full, partial (101),
/// nothing (102 to 115), partial (116), full (117 to 122), partial (123, 89.5% of the
/// rows). The run holds all of them. 123 stays out although it is only just below the
/// line, and the 14 bins xctrace never sent are counted.
#[test]
fn m1_ultra_counts_full_bins_past_its_limit() {
    let csv = include_str!("../testdata/m1ultra_window_bins.csv");
    let (kept, d, fates) = kept_bins(csv, 1, (99, 124));
    let counted: Vec<u64> = kept.iter().map(|k| k.0).collect();
    assert_eq!(counted, [99, 100, 117, 118, 119, 120, 121, 122]);
    let want = Dropped {
        outside: 0,
        partial: 3,
        never_sent: 14,
        incomplete: 0,
        missing: 0,
        no_ioreport: 0,
    };
    assert_eq!(d, want);
    for b in [101, 116, 123] {
        assert_eq!(fate_of(&fates, b), Some(Why::Partial), "bin {b}");
    }
    assert!(recorded_bins(csv).iter().all(|b| b.incomplete == 0));
    let (old, ..) = kept_bins(csv, 1, (99, 100));
    assert_eq!(old, kept[..1]);
    assert!(kept.iter().all(|k| (36.4..37.2).contains(&k.1)));
}

/// The M4 Max's 5 s capture of a 9 s run, bins 49 to 57: 49 to 55 full, 56 at 90.2% of
/// the rows (one counter short), 57 a few rows of some counters. Bins 50 to 55 are past
/// the limit and read like 49.
#[test]
fn m4_max_counts_full_bins_past_its_limit() {
    let csv = include_str!("../testdata/m4max_window_bins.csv");
    let (kept, d, fates) = kept_bins(csv, 14, (49, 58));
    let counted: Vec<u64> = kept.iter().map(|k| k.0).collect();
    assert_eq!(counted, [49, 50, 51, 52, 53, 54, 55]);
    assert_eq!(
        (d.outside, d.partial, d.never_sent, d.total()),
        (0, 2, 0, 2)
    );
    for b in [56, 57] {
        assert_eq!(fate_of(&fates, b), Some(Why::Partial), "bin {b}");
    }
    let (old, ..) = kept_bins(csv, 14, (49, 50));
    assert_eq!(old, kept[..1]);
    for (b, v) in &kept {
        let first = kept[0].1;
        assert!((v - first).abs() < 0.2, "bin {b}: {v} against {first}");
    }
    let (_, d, fates) = kept_bins(csv, 14, (49, 55));
    assert_eq!(d.outside, 3);
    assert_eq!(fate_of(&fates, 55), Some(Why::Outside));
}

/// An idle bin has a row or two (an M4 Max idle check: 1 row against 4,819). At the edge
/// of the counter's rows, it is left out as partial.
#[test]
fn a_bin_with_one_row_is_left_out() {
    let c = [counter(1, "F32 Utilization")];
    let (_, slots) = layout_for(&names(&["F32 Utilization"]), None, None, None).unwrap();
    let mut bins: Vec<Bin> = (0..4).map(|i| bin(i * 100 * MS, 1, 50.0)).collect();
    bins[3].rows = 1;
    let powered = powered_for(0, S, 1.0);
    let (s, d, fates) = samples(&bins, &c, &slots, 1, 0, 100 * MS, &powered, (0, S));
    assert_eq!(s.len(), 3);
    assert_eq!((d.partial, d.total()), (1, 1));
    assert_eq!(fate_of(&fates, 3), Some(Why::Partial));
}

/// Keeping interior short bins preserves part-time load phases. This rule cannot
/// distinguish those phases from interior row loss. The same bin next to a gap is partial.
#[test]
fn a_short_bin_between_bins_with_rows_is_kept() {
    let c = [counter(1, "F32 Utilization")];
    let (_, slots) = layout_for(&names(&["F32 Utilization"]), None, None, None).unwrap();
    let mut bins: Vec<Bin> = (0..5).map(|i| bin(i * 100 * MS, 1, 50.0)).collect();
    bins[2].rows = 1;
    let powered = powered_for(0, S, 1.0);
    let run = |bins: &[Bin]| samples(bins, &c, &slots, 1, 0, 100 * MS, &powered, (0, S));
    let (s, d, _) = run(&bins);
    assert_eq!((s.len(), d.partial), (5, 0));
    bins.remove(3);
    let (s, d, fates) = run(&bins);
    assert_eq!((s.len(), d.partial), (3, 1));
    assert_eq!(fate_of(&fates, 2), Some(Why::Partial));
}

fn with_last_bin(change: impl Fn(&mut Vec<Bin>)) -> (Vec<Sample>, Dropped, Fates) {
    let c = [counter(1, "F32 Utilization"), counter(2, "F16 Utilization")];
    let (_, slots) = layout_for(&names(&["F32 Utilization"]), None, None, None).unwrap();
    let mut bins: Vec<Bin> = (0..4)
        .flat_map(|i| [bin(i * 100 * MS, 1, 50.0), bin(i * 100 * MS, 2, 5.0)])
        .collect();
    change(&mut bins);
    let powered = powered_for(0, S, 1.0);
    samples(&bins, &c, &slots, 1, 0, 100 * MS, &powered, (0, 400 * MS))
}

/// Diagnostics must obey the same inclusive 95% threshold as unit counters.
#[test]
fn a_diagnostic_below_95_percent_or_gone_leaves_the_bin_out() {
    let (s, d, _) = with_last_bin(|b| b[7].rows = 76);
    assert_eq!((s.len(), d.partial), (4, 0));
    let (s, d, fates) = with_last_bin(|b| b[7].rows = 75);
    assert_eq!((s.len(), d.partial), (3, 1));
    assert_eq!(fate_of(&fates, 3), Some(Why::Partial));
    let (s, d, _) = with_last_bin(|b| {
        b.pop();
    });
    assert_eq!((s.len(), d.partial, d.missing), (3, 1, 0));
}

/// Bins xctrace never sent are counted inside the run, between the capture's first and
/// last bin with rows: rows in bins 0 and 3, a run over bins 1 to 3. A stray row in bin
/// 9, after the run's end, adds nothing.
#[test]
fn never_sent_bins_are_counted_across_the_capture() {
    let c = [counter(1, "F32 Utilization")];
    let (_, slots) = layout_for(&names(&["F32 Utilization"]), None, None, None).unwrap();
    let bins = [
        bin(0, 1, 50.0),
        bin(300 * MS, 1, 50.0),
        bin(900 * MS, 1, 50.0),
    ];
    let powered = powered_for(0, S, 1.0);
    let run = (100 * MS, 400 * MS);
    let (s, d, _) = samples(&bins, &c, &slots, 1, 0, 100 * MS, &powered, run);
    assert_eq!((s.len(), d.outside, d.never_sent), (1, 2, 2));
    assert_eq!(d.total(), 2);
}

/// The recorded M4 Max step capture (`src/testdata/m4max_step_counters.csv`, F32's
/// per-bin sample counts, which are its rows) under the 95% rule. Its earlier rule kept
/// 79 bins and left out 9 (the run's span, from the first and last bin it kept). Of the
/// three at 32, 42 and 3,602 of a typical 4,819, bins 12 and 21 border bins with no rows
/// and are left out as partial; bin 22 sits between bins with rows and is kept.
#[test]
fn the_step_capture_loses_its_ramp_up_bins() {
    let csv = include_str!("../../../testdata/m4max_step_counters.csv");
    let first = 3.346536;
    let at = |s: &str| ((s.parse::<f64>().unwrap() - first) * 10.0).round() as u64;
    let bins: Vec<Bin> = csv
        .lines()
        .skip(1)
        .map(|l| {
            let f: Vec<&str> = l.split(',').collect();
            let rows: u64 = f[4].parse().unwrap();
            Bin {
                rows,
                samples: rows,
                ..bin(at(f[0]) * 100 * MS, 14, f[6].parse().unwrap())
            }
        })
        .collect();
    assert_eq!(bins.len(), 88);
    let c = [counter(14, "F32 Utilization")];
    let (_, slots) = layout_for(&names(&["F32 Utilization"]), None, None, None).unwrap();
    let powered = powered_for(0, 20 * S, 1.0);
    let run = (12 * 100 * MS, 99 * 100 * MS);
    let (s, d, fates) = samples(&bins, &c, &slots, 1, 0, 100 * MS, &powered, run);
    assert_eq!((s.len(), d.outside, d.partial, d.total()), (77, 9, 2, 11));
    for b in [12, 21] {
        assert_eq!(fate_of(&fates, b), Some(Why::Partial), "bin {b}");
    }
    assert_eq!(fate_of(&fates, 0), Some(Why::Outside));
}

/// A counter whose rows fall to zero in later bins is still held to its typical count:
/// diagnostic rows `[80, 0, 0]` leave the two bins that lost it out as partial.
#[test]
fn a_diagnostic_that_disappears_leaves_its_bins_out() {
    let c = [counter(1, "F32 Utilization"), counter(2, "F16 Utilization")];
    let (_, slots) = layout_for(&names(&["F32 Utilization"]), None, None, None).unwrap();
    let mut bins: Vec<Bin> = (0..3).map(|i| bin(i * 100 * MS, 1, 50.0)).collect();
    bins.push(bin(0, 2, 5.0));
    bins.push(Bin {
        rows: 0,
        ..bin(100 * MS, 2, 5.0)
    });
    let powered = powered_for(0, S, 1.0);
    let run = (0, 300 * MS);
    let (s, d, fates) = samples(&bins, &c, &slots, 1, 0, 100 * MS, &powered, run);
    assert_eq!((s.len(), d.partial, d.missing), (1, 2, 0));
    assert_eq!(fate_of(&fates, 1), Some(Why::Partial));
    assert_eq!(fate_of(&fates, 2), Some(Why::Partial));
}

/// A unit's counter that no bin of the window has gives no typical count to fall below,
/// so each bin is missing it and none survives.
#[test]
fn a_unit_counter_absent_all_window_is_missing_in_every_bin() {
    let c = [counter(1, "F32 Utilization"), counter(2, "F16 Utilization")];
    let both = names(&["F32 Utilization", "F16 Utilization"]);
    let (_, slots) = layout_for(&both, Some("G13X"), Some(ULTRA), None).unwrap();
    let bins: Vec<Bin> = (0..3).map(|i| bin(i * 100 * MS, 1, 50.0)).collect();
    let powered = powered_for(0, S, 1.0);
    let run = (0, 300 * MS);
    let (s, d, fates) = samples(&bins, &c, &slots, 1, 0, 100 * MS, &powered, run);
    assert!(s.is_empty());
    assert_eq!((d.missing, d.partial, d.total()), (3, 0, 3));
    for b in 0..3 {
        assert_eq!(fate_of(&fates, b), Some(Why::Missing), "bin {b}");
    }
}

/// A diagnostic from fewer ring buffers than the chip has, in a bin whose every counter
/// has its full rows, leaves the bin out as incomplete, not partial.
#[test]
fn a_diagnostic_with_a_short_ring_set_leaves_the_bin_out() {
    let (s, d, fates) = with_last_bin(|b| b[7].incomplete = 1);
    assert_eq!(s.len(), 3);
    assert_eq!((d.incomplete, d.partial, d.missing), (1, 0, 0));
    assert_eq!(fate_of(&fates, 3), Some(Why::Incomplete));
}

fn recorded_names(info: &str) -> (Vec<Counter>, Vec<String>) {
    let c = xctrace_parse::counters(info.as_bytes()).unwrap();
    let names = c.iter().map(|k| k.name.clone()).collect();
    (c, names)
}

#[test]
fn the_recorded_m1_ultra_counter_table_gives_the_checked_layout() {
    let (c, ns) = recorded_names(include_str!("../testdata/m1ultra_counter_info.xml"));
    assert_eq!(c.len(), 17);
    let (l, slots) = layout_for(&ns, Some("G13X"), Some(ULTRA), None).unwrap();
    assert_eq!(l.chip_units, ["FP32+FP16"]);
    assert_eq!(slots[0], Slot::SumOf("F32 Utilization", "F16 Utilization"));
    assert_eq!(table_key(&l, Some("G13X"), Some(ULTRA)), "xctrace:m1-ultra");
    let (m1, _) = layout_for(&ns, Some("G13X"), Some("Apple M1 Max"), None).unwrap();
    assert_eq!(m1.chip_units, ["FP32"]);
}

fn recorded_capture(capture_start: u64, bounds: (u64, u64)) -> (Layout, Vec<Sample>, Dropped) {
    let c =
        xctrace_parse::counters(include_str!("../testdata/m1ultra_counter_info.xml").as_bytes())
            .unwrap();
    let recorded = xctrace_parse::bins(
        include_str!("../testdata/m1ultra_counter_values.xml").as_bytes(),
        &c,
        5 * MS,
    )
    .unwrap();
    let f32_mean = recorded.bins.iter().find(|b| b.counter == 1).unwrap().mean;
    let (layout, slots) = layout_for(&names(&["F32 Utilization"]), None, None, None).unwrap();
    let bins: Vec<Bin> = (0..50).map(|i| bin(i * 100 * MS, 1, f32_mean)).collect();
    let powered = powered_for(capture_start, 5 * S, 1.0);
    let (s, d, _) = samples(
        &bins,
        &c,
        &slots,
        1,
        capture_start,
        100 * MS,
        &powered,
        bounds,
    );
    (layout, s, d)
}

#[test]
fn a_run_longer_than_the_capture_reads_partial() {
    use crate::metrics::{chip_coverage, summarize, MIN_CHIP_COVERAGE};
    let t_start = 1_000_000 * S;
    let t_end = t_start + 20 * S;
    let start = t_start + S / 2;
    let (layout, samples, dropped) = recorded_capture(start, (t_start, start + 5 * S));
    assert_eq!((samples.len(), dropped.total()), (50, 0));
    let sum = summarize(&layout, &samples, t_start, t_end).unwrap();
    let covered = chip_coverage(sum.covered_ns, t_end - t_start);
    assert!((covered - 0.25).abs() < 1e-12, "{covered}");
    assert!(covered < MIN_CHIP_COVERAGE);
}

#[test]
fn a_short_run_with_a_late_capture_keeps_only_whole_bins_inside_it() {
    use crate::metrics::{chip_coverage, summarize, MIN_CHIP_COVERAGE};
    let t_start = 1_000_000 * S;
    let start = t_start + S + 50 * MS;
    let t_end = t_start + 4 * S;
    let (layout, samples, dropped) = recorded_capture(start, (t_start, t_end));
    assert!(samples
        .iter()
        .all(|x| x.start_ns >= t_start && x.end_ns <= t_end));
    assert!(samples.iter().all(|x| x.end_ns - x.start_ns == 100 * MS));
    assert_eq!(samples.len(), 29);
    assert_eq!(dropped.outside, 21);
    let sum = summarize(&layout, &samples, t_start, t_end).unwrap();
    let covered = chip_coverage(sum.covered_ns, t_end - t_start);
    assert!((covered - 0.725).abs() < 1e-12, "{covered}");
    assert!(covered < MIN_CHIP_COVERAGE);
}

#[test]
fn a_recorded_m4_max_bin_without_a_limiter_changes_no_number() {
    use crate::metrics::summarize;
    let (c, all) = recorded_names(include_str!("../testdata/m4max_counter_info.xml"));
    let recorded = xctrace_parse::bins(
        include_str!("../testdata/m4max_limiter_values.xml").as_bytes(),
        &c,
        100 * MS,
    )
    .unwrap();
    let second = 2 * S + 100 * MS;
    let bins: Vec<Bin> = recorded
        .bins
        .into_iter()
        .filter(|b| b.start_ns == second)
        .collect();
    let f32_limiter = c.iter().find(|k| k.name == "F32 Limiter").unwrap().id;
    assert!(!bins.is_empty() && bins.iter().all(|b| b.counter != f32_limiter));
    for l in LIMITERS {
        assert!(
            all.iter().any(|n| n == l.0) && all.iter().any(|n| n == l.1),
            "{l:?}"
        );
    }
    let plain: Vec<String> = all
        .iter()
        .filter(|n| !n.contains("Limiter"))
        .cloned()
        .collect();
    let (l, slots) = layout_for(&all, Some("G16X"), Some("Apple M4 Max"), None).unwrap();
    let (l0, slots0) = layout_for(&plain, Some("G16X"), Some("Apple M4 Max"), None).unwrap();
    assert!(l.diagnostics.contains(&"FP32 limiter"));
    let start = 1_000_000 * S;
    let powered = powered_for(start, 10 * S, 1.0);
    let run = |l: &Layout, slots: &[Slot]| {
        let (kept, d, _) = samples(
            &bins,
            &c,
            slots,
            1,
            start,
            100 * MS,
            &powered,
            (start, start + 10 * S),
        );
        assert_eq!((kept.len(), d.total()), (1, 0));
        summarize(l, &kept, start + second, start + second + 100 * MS).unwrap()
    };
    let (with, without) = (run(&l, &slots), run(&l0, &slots0));
    assert_eq!(with.die_util, without.die_util);
    assert_eq!(with.compute_util, without.compute_util);
    assert_eq!(with.memory_util, without.memory_util);
    assert_eq!(with.engine, without.engine);
    assert_eq!(with.units, without.units);
    assert_eq!(with.limiting, without.limiting);
}

#[test]
fn every_counter_has_a_row_in_every_bin_with_the_bins_fate() {
    let counters = vec![counter(0, "A"), counter(1, "B")];
    let (slots, powered) = (vec![Slot::Counter("A")], powered_for(7 * S, S, 1.0));
    let mut thin = bin(100 * MS, 0, 3.0);
    thin.rows = 10;
    let bins = [bin(0, 0, 1.0), bin(0, 1, 2.0), thin];
    let got = analyze(
        &bins,
        &counters,
        &slots,
        1,
        7 * S,
        100 * MS,
        &powered,
        (7 * S, 8 * S),
    )
    .unwrap();
    let shown: Vec<_> = got
        .rows
        .iter()
        .map(|r| (r.start_ns - 7 * S, r.name.as_str(), r.mean, r.left_out))
        .collect();
    assert_eq!(
        shown,
        [
            (0, "A", Some(1.0), None),
            (0, "B", Some(2.0), None),
            (100 * MS, "A", Some(3.0), Some("partial_rows")),
            (100 * MS, "B", None, Some("partial_rows")),
        ]
    );
    assert_eq!(got.rows[3].samples, 0);
    assert_eq!(got.rows[0].end_ns - got.rows[0].start_ns, 100 * MS);
    assert_eq!((got.bins_with_rows, got.typical[&1]), (2, 80.0));
}

#[test]
fn each_reason_has_its_own_word() {
    let words: Vec<_> = [
        Why::Outside,
        Why::Partial,
        Why::Incomplete,
        Why::Missing,
        Why::NoIoreport,
    ]
    .map(Why::slug)
    .into();
    assert_eq!(
        words,
        [
            "outside_run",
            "partial_rows",
            "incomplete_rings",
            "missing_counter",
            "no_ioreport"
        ]
    );
}

const M4: &str = "Apple M4 Max";

fn m4_names() -> (Vec<Counter>, Vec<String>) {
    recorded_names(include_str!("../testdata/m4max_counter_info.xml"))
}

fn m4_summary(csv: &str) -> (crate::metrics::Summary, Layout) {
    let (c, all) = m4_names();
    let (l, slots) = layout_for(&all, Some("G16X"), Some(M4), Some(40)).unwrap();
    let bins = recorded_bins(csv);
    let start = 1_000_000 * S;
    let powered = powered_for(start, 100 * S, 1.0);
    let (kept, d, _) = samples(
        &bins,
        &c,
        &slots,
        2,
        start,
        100 * MS,
        &powered,
        (start, start + 100 * S),
    );
    assert_eq!(d.total(), 0);
    let s = crate::metrics::summarize(&l, &kept, start, start + 100 * S).unwrap();
    (s, l)
}

#[test]
fn the_recorded_m4_max_table_has_84_counters_and_the_bandwidth_ones() {
    let (c, all) = m4_names();
    assert_eq!(c.len(), 84);
    for n in ["GPU Bandwidth", "GPU Read Bandwidth", "GPU Write Bandwidth"] {
        assert!(all.iter().any(|a| a == n), "{n}");
    }
    let (l, slots) = layout_for(&all, Some("G16X"), Some(M4), Some(40)).unwrap();
    assert_eq!(l.chip_units, ["FP32", "External memory"]);
    assert_eq!(l.unit_slugs, ["fp32", "external_memory"]);
    assert_eq!(slots[1], Slot::Bandwidth("GPU Bandwidth", None, 546.0));
    assert_eq!(
        l.unit_info[1].recipe,
        Some(Recipe::GibPerSecOverPeak {
            counter: "GPU Bandwidth",
            plus: None,
            peak_gbs: 546.0
        })
    );
    assert!(l.unit_info[1]
        .note
        .unwrap()
        .contains("core count (546 GB/s). The counter only reports"));
    assert!(!l.diagnostics.contains(&"Last level cache bandwidth"));
}

#[test]
fn a_recorded_generate_reads_memory_limited() {
    let (s, l) = m4_summary(include_str!("../testdata/m4max_generate_bins.csv"));
    let (fp32, mem) = (s.units[0].unwrap(), s.units[1].unwrap());
    assert!((fp32 - 18.5).abs() < 0.2, "{fp32}");
    assert!((mem - 66.3).abs() < 0.2, "{mem}");
    assert_eq!(
        s.limiting.map(|i| l.units().nth(i).unwrap()),
        Some("External memory")
    );
    assert!((s.die_util - 66.3).abs() < 3.0, "{}", s.die_util);
}

#[test]
fn a_recorded_fma_load_reads_fp32_limited_with_memory_near_zero() {
    let (s, l) = m4_summary(include_str!("../testdata/m4max_load_bins.csv"));
    let (fp32, mem) = (s.units[0].unwrap(), s.units[1].unwrap());
    assert!((fp32 - 89.3).abs() < 0.2, "{fp32}");
    assert!((mem - 0.2).abs() < 0.1, "{mem}");
    assert_eq!(s.limiting.map(|i| l.units().nth(i).unwrap()), Some("FP32"));
}

#[test]
fn memory_is_scaled_by_the_powered_share_as_fp32_is() {
    let c = [counter(1, "F32 Utilization"), counter(2, "GPU Bandwidth")];
    let (_, slots) = layout_for(
        &names(&["F32 Utilization", "GPU Bandwidth"]),
        Some("G16X"),
        Some(M4),
        Some(40),
    )
    .unwrap();
    let bins = [bin(0, 1, 80.0), bin(0, 2, 100.0)];
    let (s, d, _) = samples(
        &bins,
        &c,
        &slots,
        2,
        0,
        100 * MS,
        &powered_for(0, S, 0.5),
        (0, S),
    );
    assert_eq!(d.total(), 0);
    assert_eq!(s[0].values[0], 40.0);
    let want = 0.5 * 100.0 * 100.0 * 1.073_741_824 / 546.0;
    assert!((s[0].values[1] - want).abs() < 1e-9);
}

#[test]
fn m1_ultra_memory_sums_read_and_write_then_scales_as_fp32_does() {
    let c = [
        counter(1, "F32 Utilization"),
        counter(2, "F16 Utilization"),
        counter(3, "GPU Read Bandwidth"),
        counter(4, "GPU Write Bandwidth"),
    ];
    let (_, slots) = layout_for(
        &names(&[
            "F32 Utilization",
            "F16 Utilization",
            "GPU Read Bandwidth",
            "GPU Write Bandwidth",
        ]),
        Some("G13X"),
        Some(ULTRA),
        Some(48),
    )
    .unwrap();
    let bins = [
        bin(0, 1, 40.0),
        bin(0, 2, 20.0),
        bin(0, 3, 100.0),
        bin(0, 4, 50.0),
    ];
    let (s, d, _) = samples(
        &bins,
        &c,
        &slots,
        2,
        0,
        100 * MS,
        &powered_for(0, S, 0.5),
        (0, S),
    );
    assert_eq!(d.total(), 0);
    assert_eq!(s[0].values[0], 30.0);
    let want = 0.5 * 100.0 * 150.0 * 1.073_741_824 / 800.0;
    assert!((s[0].values[1] - want).abs() < 1e-9);
}

#[test]
fn a_chip_without_a_peak_entry_has_no_memory_unit() {
    let (_, all) = m4_names();
    for (chip, cores) in [
        (M4, None),
        (M4, Some(32)),
        ("Apple M4 Pro", Some(40)),
        (ULTRA, Some(76)),
    ] {
        let (l, _) = layout_for(&all, Some("G16X"), Some(chip), cores).unwrap();
        assert_eq!(l.chip_units.len(), 1, "{chip} {cores:?}");
    }
}

#[test]
fn a_table_without_gpu_bandwidth_has_no_memory_unit() {
    let (_, all) = m4_names();
    let without: Vec<String> = all.into_iter().filter(|n| n != "GPU Bandwidth").collect();
    let (l, _) = layout_for(&without, Some("G16X"), Some(M4), Some(40)).unwrap();
    assert_eq!(l.chip_units, ["FP32"]);
}

#[test]
fn the_m1_ultra_recipe_json_names_the_second_counter() {
    use crate::run::recipe_json;
    let (l, _) = layout_for(&names(ULTRA_COUNTERS), Some("G13X"), Some(ULTRA), Some(48)).unwrap();
    assert_eq!(
        recipe_json(&l.unit_info[1].recipe.unwrap()),
        serde_json::json!({ "gib_per_sec_over_peak": {
            "counter": "GPU Read Bandwidth", "plus": "GPU Write Bandwidth",
            "peak_gbs": 800.0, "gb_per_gib": 1.073_741_824 } })
    );
}

#[test]
fn the_memory_recipe_json_carries_the_conversion_and_peak() {
    use crate::run::recipe_json;
    let (_, all) = m4_names();
    let (l, _) = layout_for(&all, Some("G16X"), Some(M4), Some(40)).unwrap();
    assert_eq!(
        recipe_json(&l.unit_info[1].recipe.unwrap()),
        serde_json::json!({ "gib_per_sec_over_peak": {
            "counter": "GPU Bandwidth", "peak_gbs": 546.0, "gb_per_gib": 1.073_741_824 } })
    );
}

fn powered_list(csv: &str) -> Vec<Powered> {
    csv.lines()
        .skip(1)
        .map(|l| {
            let (t, pct) = l.split_once(',').unwrap();
            let start_ns: u64 = t.parse().unwrap();
            Powered {
                start_ns,
                end_ns: start_ns + 100 * MS,
                fraction: pct.parse::<f64>().unwrap() / 100.0,
            }
        })
        .collect()
}

fn copy_memory(bins: &str, powered: &str) -> f64 {
    let (c, all) = m4_names();
    let (l, slots) = layout_for(&all, Some("G16X"), Some(M4), Some(40)).unwrap();
    let powered = powered_list(powered);
    let window = (powered[0].start_ns, powered.last().unwrap().end_ns);
    let kept = samples(
        &recorded_bins(bins),
        &c,
        &slots,
        2,
        0,
        100 * MS,
        &powered,
        window,
    );
    assert_eq!(kept.0.len(), powered.len());
    assert_eq!(kept.1.never_sent, 0);
    let s = crate::metrics::summarize(&l, &kept.0, window.0, window.1).unwrap();
    s.units[1].unwrap()
}

#[test]
fn a_half_duty_copy_reads_29_77_percent() {
    let m = copy_memory(
        include_str!("../testdata/m4max_copy_half_bins.csv"),
        include_str!("../testdata/m4max_copy_half_powered.csv"),
    );
    assert!((m - 29.77).abs() < 0.01, "{m}");
}

#[test]
fn a_full_duty_copy_reads_near_its_bytes() {
    let m = copy_memory(
        include_str!("../testdata/m4max_copy_full_bins.csv"),
        include_str!("../testdata/m4max_copy_full_powered.csv"),
    );
    assert!((m - 83.18).abs() < 0.01, "{m}");
}

#[test]
fn the_m1_ultra_row_is_found_by_chip_and_cores() {
    assert_eq!(published_peak_gbs(Some(ULTRA), Some(48)), Some(800.0));
    assert_eq!(published_peak_gbs(Some(ULTRA), Some(64)), None);
    assert_eq!(published_peak_gbs(Some(ULTRA), None), None);
    assert_eq!(published_peak_gbs(Some(M4), Some(40)), Some(546.0));
}

#[test]
fn the_m1_ultra_layout_holds_both_units_in_table_order() {
    let (l, slots) =
        layout_for(&names(ULTRA_COUNTERS), Some("G13X"), Some(ULTRA), Some(48)).unwrap();
    assert_eq!(l.chip_units, ["FP32+FP16", "External memory"]);
    assert_eq!(l.unit_slugs, ["fp32_fp16", "external_memory"]);
    assert_eq!(
        slots[1],
        Slot::Bandwidth("GPU Read Bandwidth", Some("GPU Write Bandwidth"), 800.0)
    );
    assert_eq!(
        l.unit_info[1].recipe,
        Some(Recipe::GibPerSecOverPeak {
            counter: "GPU Read Bandwidth",
            plus: Some("GPU Write Bandwidth"),
            peak_gbs: 800.0
        })
    );
}

#[test]
fn an_unlisted_chip_layout_holds_the_compute_unit_only() {
    let (l, _) = layout_for(&names(ULTRA_COUNTERS), Some("G13X"), Some(ULTRA), Some(64)).unwrap();
    assert_eq!(l.chip_units, ["FP32+FP16"]);
}

#[test]
fn the_two_notes_differ_in_the_chip_sentence_only() {
    let (_, m4) = m4_names();
    let (m4l, _) = layout_for(&m4, Some("G16X"), Some(M4), Some(40)).unwrap();
    let (ul, _) = layout_for(&names(ULTRA_COUNTERS), Some("G13X"), Some(ULTRA), Some(48)).unwrap();
    let (a, b) = (
        m4l.unit_info[1].note.unwrap(),
        ul.unit_info[1].note.unwrap(),
    );
    let shared = "the same as FP32.";
    let tail = " It can include cache traffic on work that fits the cache.";
    assert!(a.contains(shared) && b.contains(shared));
    assert!(a.ends_with(tail) && b.ends_with(tail));
    assert!(a.contains("(546 GB/s)") && b.contains("(800 GB/s)"));
    assert!(a.contains("29.77% and 83.18%."));
    for m4_only in ["29.77%", "83.18%", "half-load", "half duty"] {
        assert!(!b.contains(m4_only), "{m4_only}");
    }
    assert!(b.contains("The recording m1ultra_cal_proof (macOS 27.2.1,"));
    assert!(b.contains("800.1 GB/s, 100.0% of 800, on a 2048 MiB copy"));
    assert!(b.contains("790.4 GB/s, 98.8%, on a 1024 MiB copy."));
    assert!(b.contains("36.64% against the load's 36.68%."));
    assert!(!b.contains("not yet measured"));
    assert!(!b.contains("weighted by the share") && a.contains("weighted by the share"));
    assert!(!b.contains("738") && !b.contains("0.99"));
}

fn analyze_with(counters: &[Counter], slots: &[Slot]) -> Result<Analysis> {
    analyze(&[], counters, slots, 1, 0, 100 * MS, &[], (0, S))
}

#[test]
fn a_repeated_name_is_refused_when_a_slot_names_it() {
    let table = recorded_names(include_str!("../testdata/m1ultra_counter_info.xml")).0;
    let ids: Vec<u32> = table
        .iter()
        .filter(|c| c.name == "Texture Write Utilization")
        .map(|c| c.id)
        .collect();
    assert_eq!(ids, [6, 7]);
    let err = analyze_with(&table, &[Slot::Counter("Texture Write Utilization")])
        .err()
        .unwrap()
        .to_string();
    assert!(
        err.contains("Texture Write Utilization") && err.contains("[6, 7]"),
        "{err}"
    );
    let err = analyze_with(
        &table,
        &[Slot::SumOf("Texture Write Utilization", "F32 Utilization")],
    )
    .err()
    .unwrap()
    .to_string();
    assert!(err.contains("more than one id"), "{err}");
}

#[test]
fn a_repeated_name_no_slot_names_costs_nothing() {
    let table = recorded_names(include_str!("../testdata/m1ultra_counter_info.xml")).0;
    let got = analyze_with(&table, &[Slot::Counter("F32 Utilization")]).unwrap();
    assert!(got.samples.is_empty());
}

#[test]
fn a_distant_bin_costs_no_time_and_counts_the_gap() {
    let c = [counter(1, "F32 Utilization")];
    let (_, slots) = layout_for(&names(&["F32 Utilization"]), None, None, None).unwrap();
    let far = 1_000_000_000 * S;
    let bins = [bin(0, 1, 50.0), bin(300 * MS, 1, 50.0), bin(far, 1, 50.0)];
    let powered = powered_for(0, S, 1.0);
    let (_, d, _) = samples(&bins, &c, &slots, 1, 0, 100 * MS, &powered, (0, S));
    assert_eq!(d.never_sent, 8);
}

#[test]
fn never_sent_follows_the_recorded_grid_when_bins_start_off_zero() {
    let c = [counter(1, "F32 Utilization")];
    let (_, slots) = layout_for(&names(&["F32 Utilization"]), None, None, None).unwrap();
    let bins = [
        bin(30 * MS, 1, 50.0),
        bin(130 * MS, 1, 50.0),
        bin(230 * MS, 1, 50.0),
        bin(430 * MS, 1, 50.0),
    ];
    let powered = powered_for(0, S, 1.0);
    let (_, d, _) = samples(&bins, &c, &slots, 1, 0, 100 * MS, &powered, (0, S));
    assert_eq!(d.never_sent, 1);
}

#[test]
fn a_window_with_no_whole_grid_bin_counts_no_gap() {
    let c = [counter(1, "F32 Utilization")];
    let (_, slots) = layout_for(&names(&["F32 Utilization"]), None, None, None).unwrap();
    let bins = [bin(0, 1, 50.0), bin(300 * MS, 1, 50.0)];
    let powered = powered_for(0, S, 1.0);
    let run = (150 * MS, 280 * MS);
    let (_, d, _) = samples(&bins, &c, &slots, 1, 0, 100 * MS, &powered, run);
    assert_eq!(d.never_sent, 0);
    let bins = [bin(0, 1, 50.0)];
    let run = (50 * MS, 175 * MS);
    let (_, d, _) = samples(&bins, &c, &slots, 1, 0, 100 * MS, &powered, run);
    assert_eq!(d.never_sent, 0);
}

fn fp32_reading(c: &crate::fixtures::MacCapture) -> (Layout, Vec<Sample>, f64) {
    let (layout, a) = c.replay();
    let at = layout.units().position(|n| n == "FP32").unwrap();
    let mean = a.samples.iter().map(|s| s.values[at]).sum::<f64>() / a.samples.len() as f64;
    (layout, a.samples, mean)
}

fn die_util(c: &crate::fixtures::MacCapture, layout: &Layout, samples: &[Sample]) -> f64 {
    let summary = crate::metrics::summarize(layout, samples, c.t_start(), c.t_end());
    summary.unwrap().die_util
}

#[test]
fn full_duty_reads_the_same_bins_and_89_15() {
    let c = crate::fixtures::m4max_full();
    let (layout, samples, mean) = fp32_reading(&c);
    let kept = c.kept(&layout);
    assert_eq!((samples.len(), kept.len()), (98, 98));
    for (got, was) in samples.iter().zip(&kept) {
        assert_eq!((got.start_ns, got.end_ns), (was.start_ns, was.end_ns));
    }
    assert!((mean - 89.1537486).abs() < 1e-6, "{mean}");
    let die = die_util(&c, &layout, &samples);
    assert!((die - 89.1537486).abs() < 1e-6, "{die}");
}

#[test]
fn the_generate_capture_reads_69_02_over_its_kept_bins() {
    let c = crate::fixtures::m4max_generate();
    let (layout, samples, fp32) = fp32_reading(&c);
    assert_eq!(samples.len(), 89);
    assert!((fp32 - 17.5461439).abs() < 1e-6, "{fp32}");
    let die = die_util(&c, &layout, &samples);
    assert!((die - 69.0185986).abs() < 1e-6, "{die}");
    let at = layout.units().position(|n| n == "External memory").unwrap();
    let memory = samples.iter().map(|s| s.values[at]).sum::<f64>() / samples.len() as f64;
    assert!((memory - die).abs() < 1e-6, "{memory} vs {die}");
}

#[test]
fn the_generate_capture_keeps_the_bins_it_kept() {
    let c = crate::fixtures::m4max_generate();
    let (layout, a) = c.replay();
    let kept = c.kept(&layout);
    assert_eq!((a.samples.len(), kept.len()), (89, 89));
    for (got, was) in a.samples.iter().zip(&kept) {
        assert_eq!((got.start_ns, got.end_ns), (was.start_ns, was.end_ns));
    }
}

#[test]
fn the_replayed_bins_carry_the_powered_weight_the_report_used() {
    for c in [
        crate::fixtures::m4max_full(),
        crate::fixtures::m4max_generate(),
    ] {
        let (layout, a) = c.replay();
        let kept = c.kept(&layout);
        for (got, was) in a.samples.iter().zip(&kept) {
            for (g, w) in got
                .values
                .iter()
                .zip(&was.values)
                .filter(|(_, w)| !w.is_nan())
            {
                assert!((g - w).abs() < 1e-6, "{g} vs {w} in {}", got.start_ns);
            }
        }
    }
}

#[test]
fn the_m1_ultra_capture_keeps_the_bins_it_kept_and_reads_the_unit_it_reported() {
    let c = crate::fixtures::m1ultra_full();
    let (layout, a) = c.analysis("Apple M1 Ultra", Some(48));
    let kept = c.kept(&layout);
    assert_eq!(a.samples.len(), kept.len());
    for (got, was) in a.samples.iter().zip(&kept) {
        assert_eq!((got.start_ns, got.end_ns), (was.start_ns, was.end_ns));
    }
    assert_eq!(layout.units().next(), Some("FP32+FP16"));
    let summary = crate::metrics::summarize(&layout, &a.samples, c.t_start(), c.t_end());
    let die = summary.unwrap().die_util;
    let reported = c.report["results"]["die_util_pct"].as_f64().unwrap();
    assert!((die - reported).abs() < 1e-6, "{die} against {reported}");
    assert_eq!(c.report["results"]["limiting_unit"], "FP32+FP16");
}
