use super::super::xctrace_template::tests::{without_f16, M1_ULTRA_INFO as M1_INFO};
use super::*;

type Fates = Vec<(u64, Option<Why>)>;

fn fate_of(fates: &Fates, bin: u64) -> Option<Why> {
    fates.iter().find(|f| f.0 == bin * 100 * MS).unwrap().1
}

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

fn compute_only(
    ns: &[String],
    family: Option<&str>,
    chip: Option<&str>,
    cores: Option<u32>,
) -> (Layout, Vec<Slot>) {
    layout_in(
        &crate::collect::peaks::without_memory_rows(),
        None,
        ns,
        (family, chip, cores),
    )
    .unwrap()
}

#[test]
fn only_checked_units_make_die_util() {
    let ns = names(ULTRA_COUNTERS);
    let (l, slots) = compute_only(&ns, Some("G13X"), Some(ULTRA), None);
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
        let (l, slots) = compute_only(&ns, family, chip, None);
        assert_eq!(l.chip_units, ["FP32"], "{family:?} {chip:?}");
        assert_eq!(l.unit_slugs, ["fp32"]);
        assert_eq!(table_key(&l, family, chip), "xctrace");
        assert_eq!(l.unit_info[0].note, Some(FP32_NOTE));
        assert_eq!(slots[0], Slot::Counter("F32 Utilization"));
        assert_eq!(
            l.unit_info[0].recipe,
            Some(Recipe::Metric("F32 Utilization"))
        );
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
    let (c, ns) = recorded_names(M1_INFO);
    assert_eq!(c.len(), 10);
    let (l, slots) = compute_only(&ns, Some("G13X"), Some(ULTRA), None);
    assert_eq!(l.chip_units, ["FP32+FP16"]);
    assert_eq!(slots[0], Slot::SumOf("F32 Utilization", "F16 Utilization"));
    assert_eq!(table_key(&l, Some("G13X"), Some(ULTRA)), "xctrace:m1-ultra");
    let (m1, _) = compute_only(&ns, Some("G13X"), Some("Apple M1 Max"), None);
    assert_eq!(m1.chip_units, ["FP32"]);
}

#[test]
fn an_m1_ultra_list_without_f16_gives_fp32_alone() {
    let (c, ns) = recorded_names(&without_f16());
    assert_eq!(c.len(), 9);
    assert!(ns.iter().all(|n| n != "F16 Utilization"));
    let (l, slots) = compute_only(&ns, Some("G13X"), Some(ULTRA), None);
    assert_eq!(l.chip_units, ["FP32"]);
    assert_eq!(slots[0], Slot::Counter("F32 Utilization"));
}

fn recorded_capture(capture_start: u64, bounds: (u64, u64)) -> (Layout, Vec<Sample>, Dropped) {
    let c = xctrace_parse::counters(M1_INFO.as_bytes()).unwrap();
    let f32_mean = 38.5;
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
    let second = 100 * MS;
    let bins: Vec<Bin> = recorded
        .bins
        .into_iter()
        .filter(|b| b.start_ns == second)
        .collect();
    // Fixture bin 1 has counters 0 to 69: no MMU or LLC Limiter row.
    let missing = |name: &str| c.iter().find(|k| k.name == name).unwrap().id;
    let (mmu, llc) = (missing("MMU Limiter"), missing("Last Level Cache Limiter"));
    assert_eq!(bins.len(), 70);
    assert!(bins.iter().all(|b| b.counter != mmu && b.counter != llc));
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

const FP32_NOTE: &str = "FP32: Instruments' F32 Utilization. Percent of the peak at the live GPU \
    clock, weighted by the GPU's powered-time share. FP16 isn't counted on this chip. Where \
    the chip has F16 Utilization, it is a diagnostic.";

const M4_MEMORY_NOTE: &str = "GPU Bandwidth, converted from GiB/s to GB/s, divided by 546 GB/s \
    (Apple, https://support.apple.com/en-us/121553, \
    read 2026-12-20; chip data 2026-12-20, embedded) and weighted by the GPU's powered-time share.";

fn m4_names() -> (Vec<Counter>, Vec<String>) {
    recorded_names(include_str!("../testdata/m4max_counter_info.xml"))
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
    assert_eq!(l.unit_info[1].note, Some(M4_MEMORY_NOTE));
    assert!(!l.diagnostics.contains(&"Last level cache bandwidth"));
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
fn a_bin_of_273_gib_per_s_with_the_gpu_powered_reads_53_687_percent() {
    let c = [counter(1, "F32 Utilization"), counter(2, "GPU Bandwidth")];
    let ns = names(&["F32 Utilization", "GPU Bandwidth"]);
    let (_, slots) = layout_for(&ns, Some("G16X"), Some(M4), Some(40)).unwrap();
    let bins = [bin(0, 1, 80.0), bin(0, 2, 273.0)];
    let powered = powered_for(0, S, 1.0);
    let (s, _, _) = samples(&bins, &c, &slots, 2, 0, 100 * MS, &powered, (0, S));
    assert!(
        (s[0].values[1] - 53.687).abs() < 0.001,
        "{}",
        s[0].values[1]
    );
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
fn a_chip_with_no_row_has_no_memory_unit() {
    let (_, all) = m4_names();
    for (chip, cores) in [("Apple M9 Max", Some(40)), (M4, Some(36)), (M4, None)] {
        let (l, _) = layout_for(&all, Some("G16X"), Some(chip), cores).unwrap();
        assert_eq!(l.chip_units.len(), 1, "{chip} {cores:?}");
    }
}

#[test]
fn a_profile_without_bandwidth_counters_has_no_memory_unit() {
    let (_, all) = m4_names();
    let without: Vec<String> = all
        .into_iter()
        .filter(|n| !n.contains("Bandwidth"))
        .collect();
    let (l, _) = layout_for(&without, Some("G16X"), Some(M4), Some(40)).unwrap();
    assert_eq!(l.chip_units, ["FP32"]);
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
fn the_unit_notes_read_as_the_feature_gives_them() {
    let (_, m4) = m4_names();
    let (m4l, _) = layout_for(&m4, Some("G16X"), Some(M4), Some(40)).unwrap();
    let (ul, _) = layout_for(&names(ULTRA_COUNTERS), Some("G13X"), Some(ULTRA), Some(48)).unwrap();
    assert_eq!(m4l.unit_info[0].note, Some(FP32_NOTE));
    assert_eq!(m4l.unit_info[1].note, Some(M4_MEMORY_NOTE));
    assert_eq!(
        ul.unit_info[0].note,
        Some(
            "FP32+FP16 is F32 Utilization plus F16 Utilization. Percent of the peak at the live \
             GPU clock, weighted by the GPU's powered-time share."
        )
    );
    assert_eq!(
        ul.unit_info[1].note,
        Some(
            "GPU Read Bandwidth plus GPU Write Bandwidth, converted from GiB/s to GB/s, divided \
             by 800 GB/s (Apple, https://support.apple.com/en-us/111900, \
             read 2026-12-20; chip data 2026-12-20, embedded) and weighted by the GPU's powered-time share."
        )
    );
}

fn analyze_with(counters: &[Counter], slots: &[Slot]) -> Result<Analysis> {
    analyze(&[], counters, slots, 1, 0, 100 * MS, &[], (0, S))
}

#[test]
fn a_repeated_name_is_refused_when_a_slot_names_it() {
    let table = recorded_names(M1_INFO).0;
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
    let table = recorded_names(M1_INFO).0;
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

const T0: u64 = 1_000_000 * S;

/// The kept and reason columns of a recorded `counters.csv` beside its bins: what the
/// build that wrote the file did with each bin.
struct Recorded {
    bins: Vec<Bin>,
    reasons: Vec<(u64, String)>,
    run: (u64, u64),
    t0: f64,
}

fn grid(t: f64, t0: f64) -> u64 {
    ((t - t0) * 10.0).round() as u64 * 100 * MS
}

fn recorded(csv: &str) -> Recorded {
    let rows: Vec<Vec<&str>> = csv
        .lines()
        .skip(1)
        .map(|l| l.split(',').collect())
        .collect();
    let t0: f64 = rows[0][0].parse().unwrap();
    let mut bins = Vec::new();
    let mut reasons: Vec<(u64, String)> = Vec::new();
    for f in &rows {
        let at = grid(f[0].parse().unwrap(), t0);
        if reasons.last().is_none_or(|r| r.0 != at) {
            reasons.push((at, f[8].to_string()));
        }
        let n: u64 = f[9].parse().unwrap();
        if n > 0 {
            bins.push(Bin {
                start_ns: at,
                counter: f[2].parse().unwrap(),
                mean: f[6].parse().unwrap(),
                samples: f[4].parse().unwrap(),
                incomplete: f[5].parse().unwrap(),
                rows: n,
            });
        }
    }
    let mut inside = reasons.iter().filter(|r| r.1 != "outside_run");
    let lo = inside.clone().next().unwrap().0;
    let hi = inside.next_back().unwrap().0 + 100 * MS;
    Recorded {
        bins,
        reasons,
        run: (lo, hi),
        t0,
    }
}

/// `samples.csv` rows as the powered share of each bin: t_start_s and the last column.
fn recorded_powered(csv: &str, t0: f64) -> Vec<Powered> {
    csv.lines()
        .skip(1)
        .map(|l| {
            let f: Vec<&str> = l.split(',').collect();
            let start_ns = T0 + grid(f[0].parse().unwrap(), t0);
            Powered {
                start_ns,
                end_ns: start_ns + 100 * MS,
                fraction: f.last().unwrap().parse::<f64>().unwrap() / 100.0,
            }
        })
        .collect()
}

/// Replays a recorded capture's bins through `analyze` and checks that every row has the
/// reason the recording gives it.
fn replay(
    csv: &str,
    table: &str,
    chip: (&str, &str, u32),
    powered: Option<&str>,
) -> (Recorded, Analysis, Layout) {
    let (c, ns) = recorded_names(table);
    let (layout, slots) = layout_for(&ns, Some(chip.0), Some(chip.1), Some(chip.2)).unwrap();
    let rec = recorded(csv);
    let powered = powered.map_or_else(
        || powered_for(T0, 1000 * S, 1.0).to_vec(),
        |p| recorded_powered(p, rec.t0),
    );
    let bins: Vec<Bin> = rec.bins.clone();
    let run = (T0 + rec.run.0, T0 + rec.run.1);
    let n_units = layout.chip_units.len();
    let a = analyze(&bins, &c, &slots, n_units, T0, 100 * MS, &powered, run).unwrap();
    for r in &a.rows {
        let at = r.start_ns - T0;
        let want = &rec.reasons.iter().find(|x| x.0 == at).unwrap().1;
        assert_eq!(r.left_out.unwrap_or(""), want, "bin at {at} ns, {}", r.name);
    }
    (rec, a, layout)
}

fn mean_of(rec: &Recorded, offset: u64, id: u32) -> f64 {
    rec.bins
        .iter()
        .find(|b| b.start_ns == offset && b.counter == id)
        .unwrap()
        .mean
}

const M4_INFO: &str = include_str!("../testdata/m4max_counter_info.xml");

/// m4max_window_bins.csv: 7 bins of an M4 Max capture, 2 outside the run, 1 partial
/// (rows short beside a bin the file leaves out), 4 kept.
#[test]
fn m4_max_window_bins_keep_the_bins_the_recording_kept() {
    let (rec, a, l) = replay(
        include_str!("../testdata/m4max_window_bins.csv"),
        M4_INFO,
        ("G16X", M4, 40),
        None,
    );
    assert_eq!(
        (a.samples.len(), a.dropped.outside, a.dropped.partial),
        (4, 2, 1)
    );
    // Ids: 14 is F32, 76 is GPU Bandwidth against 546 GB/s.
    for s in &a.samples {
        let at = s.start_ns - T0;
        assert_eq!(s.values[0], mean_of(&rec, at, 14));
        let want = 100.0 * mean_of(&rec, at, 76) * 1.073_741_824 / 546.0;
        assert!((s.values[1] - want).abs() < 1e-9);
    }
    assert!((a.samples[0].values[0] - 89.385_137_694_743_95).abs() < 1e-9);
    assert!((a.samples[0].values[1] - 0.243_051_288_489_449_44).abs() < 1e-9);
    let (lo, hi) = (a.samples[0].start_ns, a.samples[3].end_ns);
    let s = crate::metrics::summarize(&l, &a.samples, lo, hi).unwrap();
    assert_eq!(s.limiting.map(|i| l.units().nth(i).unwrap()), Some("FP32"));
}

fn copy_memory(bins: &str, powered: &str) -> f64 {
    let (_, a, l) = replay(bins, M4_INFO, ("G16X", M4, 40), Some(powered));
    let rows: Vec<Vec<f64>> = powered
        .lines()
        .skip(1)
        .map(|l| l.split(',').map(|x| x.parse().unwrap()).collect())
        .collect();
    assert_eq!((a.samples.len(), a.dropped.never_sent), (rows.len(), 0));
    for (s, r) in a.samples.iter().zip(&rows) {
        assert!(
            (s.values[1] - r[4]).abs() < 1e-6,
            "{} vs {}",
            s.values[1],
            r[4]
        );
    }
    let window = (a.samples[0].start_ns, a.samples.last().unwrap().end_ns);
    let s = crate::metrics::summarize(&l, &a.samples, window.0, window.1).unwrap();
    s.units[1].unwrap()
}

#[test]
fn a_recorded_powered_share_is_a_run_of_whole_bins_below_1() {
    let rows = recorded_powered(include_str!("../testdata/m4max_copy_full_powered.csv"), 0.0);
    assert_eq!(rows.len(), 47);
    assert!(rows.iter().all(|p| p.end_ns - p.start_ns == 100 * MS));
    assert!(rows.windows(2).all(|w| w[0].start_ns < w[1].start_ns));
    assert!(rows.iter().all(|p| (0.95..=1.0).contains(&p.fraction)));
    assert!(rows.iter().any(|p| p.fraction < 1.0));
}

#[test]
fn a_full_duty_copy_reads_near_its_bytes() {
    let Some(run) = crate::fixtures::Capture::open(crate::env::APPLE_RUN_DIR) else {
        return;
    };
    let bins = run.read("m4max/R6/counters.csv");
    let m = copy_memory(&bins, &run.read("m4max/R6/samples.csv"));
    assert!((m - 82.943_576_327_827_54).abs() < 1e-6, "{m}");
}

fn memory_bound(fraction: f64) -> crate::metrics::Summary {
    let (c, _) = m4_names();
    let (l, slots) = layout_for(&m4_names().1, Some("G16X"), Some(M4), Some(40)).unwrap();
    let id = |name: &str| c.iter().find(|k| k.name == name).unwrap().id;
    let gib = 80.0 * 546.0 / 100.0 / 1.073_741_824;
    let bins: Vec<Bin> = (0..10)
        .flat_map(|i| {
            [
                bin(i * 100 * MS, id("F32 Utilization"), 5.0),
                bin(i * 100 * MS, id("GPU Bandwidth"), gib),
            ]
        })
        .collect();
    let powered = powered_for(T0, S, fraction);
    let (kept, d, _) = samples(
        &bins,
        &c,
        &slots,
        l.chip_units.len(),
        T0,
        100 * MS,
        &powered,
        (T0, T0 + S),
    );
    assert_eq!((kept.len(), d.total()), (10, 0));
    crate::metrics::summarize(&l, &kept, T0, T0 + S).unwrap()
}

#[test]
fn a_memory_bound_run_reads_memory_limited() {
    let s = memory_bound(1.0);
    let (fp32, mem) = (s.units[0].unwrap(), s.units[1].unwrap());
    assert!(
        (fp32 - 5.0).abs() < 1e-9 && (mem - 80.0).abs() < 1e-9,
        "{fp32} {mem}"
    );
    let (l, _) = layout_for(&m4_names().1, Some("G16X"), Some(M4), Some(40)).unwrap();
    assert_eq!(
        s.limiting.map(|i| l.units().nth(i).unwrap()),
        Some("External memory")
    );
}

#[test]
fn a_powered_share_below_1_weights_each_reading() {
    let s = memory_bound(0.5);
    let (fp32, mem) = (s.units[0].unwrap(), s.units[1].unwrap());
    assert!(
        (fp32 - 2.5).abs() < 1e-9 && (mem - 40.0).abs() < 1e-9,
        "{fp32} {mem}"
    );
}

#[test]
fn the_recipes_name_the_counters_peak_and_conversion() {
    assert_eq!(
        FP32_FP16.recipe(None),
        Recipe::SumOf("F32 Utilization", "F16 Utilization")
    );
    assert_eq!(FP32_ALONE.recipe(None), Recipe::Metric("F32 Utilization"));
    let (l, _) = layout_for(&m4_names().1, Some("G16X"), Some(M4), Some(40)).unwrap();
    assert_eq!(
        l.unit_info[1].recipe,
        Some(Recipe::GibPerSecOverPeak {
            counter: "GPU Bandwidth",
            plus: None,
            peak_gbs: 546.0
        })
    );
    let ns = names(ULTRA_COUNTERS);
    let (l, _) = layout_for(&ns, Some("G13X"), Some(ULTRA), Some(48)).unwrap();
    assert_eq!(
        l.unit_info[1].recipe,
        Some(Recipe::GibPerSecOverPeak {
            counter: "GPU Read Bandwidth",
            plus: Some("GPU Write Bandwidth"),
            peak_gbs: 800.0
        })
    );
}

/// The recorded tables' diagnostics, in the order docs/features/apple/03 lists them.
#[test]
fn the_recorded_tables_list_their_diagnostics_in_order() {
    let ns = names(ULTRA_COUNTERS);
    let (l, _) = layout_for(&ns, Some("G13X"), Some(ULTRA), Some(48)).unwrap();
    assert_eq!(
        l.diagnostics,
        [
            "FP32",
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
    let (_, ns) = m4_names();
    let (l, _) = layout_for(&ns, Some("G16X"), Some(M4), Some(40)).unwrap();
    assert_eq!(
        l.diagnostics,
        [
            "FP16",
            "Integer and conditional",
            "Integer and complex",
            "L1 busy",
            "ALU",
            "Last level cache busy",
            "MMU busy",
            "FP32 limiter",
            "FP16 limiter",
            "Integer and conditional limiter",
            "Integer and complex limiter",
            "L1 limiter",
            "Last level cache limiter",
            "MMU limiter",
            "GPU powered"
        ]
    );
}

const M4_PEAKS_FILE: &str = r#"{"schema":1,"version":"2027-01-01","rows":[{"chip":"Apple M4 Max",
    "cores":40,"memory_gb":null,"gbs":600,"source":"https://www.apple.com/x","date":"2027-01-01"}]}"#;

fn bandwidth_peak(l: &Layout) -> f64 {
    match l.unit_info[1].recipe {
        Some(Recipe::GibPerSecOverPeak { peak_gbs, .. }) => peak_gbs,
        ref other => panic!("{other:?}"),
    }
}

#[test]
fn a_peaks_override_changes_the_bandwidth_recipe_and_names_its_origin() {
    let (_, all) = m4_names();
    let id = (Some("G16X"), Some(M4), Some(40));
    let embedded = crate::collect::peaks::pick(None, None).unwrap();
    let (base, _) = layout_in(&embedded, None, &all, id).unwrap();
    assert_eq!(bandwidth_peak(&base), 546.0);
    let file = std::env::temp_dir().join(format!("diescope-peaks-units-{}", std::process::id()));
    std::fs::write(&file, M4_PEAKS_FILE).unwrap();
    let over = crate::collect::peaks::pick(Some(&file), None).unwrap();
    let (l, slots) = layout_in(&over, None, &all, id).unwrap();
    assert_eq!(bandwidth_peak(&l), 600.0);
    assert!(matches!(slots[1], Slot::Bandwidth(_, None, p) if p == 600.0));
    let note = l.unit_info[1].note.unwrap();
    assert!(note.contains("chip data 2027-01-01, override"), "{note}");
    assert!(
        note.contains("https://www.apple.com/x, read 2027-01-01"),
        "{note}"
    );
}

#[test]
fn peaks_for_an_unknown_chip_give_one_note_and_no_memory_unit() {
    let (_, all) = m4_names();
    let t = crate::collect::peaks::pick(None, None).unwrap();
    let id = (Some("G16X"), Some("Apple M9 Max"), Some(40));
    let (l, _) = layout_in(&t, None, &all, id).unwrap();
    assert_eq!(l.chip_units, ["FP32"]);
    let notes = missing_notes(&t, None, "Apple M9 Max", Some(40));
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("Apple M9 Max") && notes[0].contains("--peaks FILE"));
    assert!(missing_notes(&t, None, M4, Some(40)).is_empty());
}
