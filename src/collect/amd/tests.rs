use super::*;

#[test]
fn bus_ids_become_hsa_locations() {
    assert_eq!(location("0000:ab:00.0").unwrap(), (0, 0xab00));
    assert_eq!(
        location("feed:ab:0c.3").unwrap(),
        (0xfeed, 0xab << 8 | 0x0c << 3 | 3)
    );
    assert_eq!(
        location("0001:8c:1f.7").unwrap(),
        (1, 0x8c << 8 | 0x1f << 3 | 7)
    );
    for bad in [
        "nonsense",
        "0000:100:00.0",
        "0000:ab:20.0",
        "0000:ab:00.8",
        "ab:0c.3",
    ] {
        assert!(location(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_gpu_that_isnt_an_mi300x_is_refused() {
    for (name, arch) in [
        ("AMD Instinct MI300A", "gfx942"),
        ("AMD Instinct MI325X", "gfx942"),
        ("AMD Radeon RX 7900", "gfx1100"),
    ] {
        assert_eq!(
            refusal(Some(arch), name, Some(0x74a1)).unwrap(),
            format!("no AMD counter table for {name}; table: MI300X")
        );
    }
}

#[test]
fn an_mi300x_with_another_pci_device_id_is_refused() {
    assert_eq!(
        refusal(Some("gfx942"), "AMD Instinct MI300X", Some(0x74a2)).unwrap(),
        "no AMD counter table for AMD Instinct MI300X; PCI device ID: 0x74a2; table: 0x74a1, 0x74b5"
    );
    assert!(refusal(Some("gfx942"), "AMD Instinct MI300X", None)
        .unwrap()
        .contains("couldn't read"));
    assert!(refusal(Some("gfx942"), "AMD Instinct MI300X", Some(0x74a1)).is_none());
    assert!(refusal(Some("gfx942"), "AMD Instinct MI300X VF", Some(0x74b5)).is_none());
}

#[test]
fn a_gpu_with_no_hbm_reading_is_refused() {
    let e = need_hbm(None, "AMD Instinct MI300X VF").err().unwrap();
    assert_eq!(
        e.to_string(),
        "amd-smi gives no HBM reading for AMD Instinct MI300X VF"
    );
}

#[test]
#[ignore = "needs DIESCOPE_AMD_RUN_DIR: a recorded MI300X run folder"]
fn a_counter_valid_run_gives_its_die_util_and_unit_means() {
    let Some(run) = crate::fixtures::Capture::open(crate::env::AMD_RUN_DIR) else {
        return;
    };
    let csv = run.read("samples.csv");
    let layout = units::layout_for(Some("gfx942"), "AMD Instinct MI300X");
    let samples = rocprof::tests::recorded_samples(&csv, 0.0);
    let (start, end) = (
        samples.iter().map(|s| s.start_ns).min().unwrap(),
        samples.iter().map(|s| s.end_ns).max().unwrap(),
    );
    let m = crate::metrics::summarize(&layout, &samples, start, end).unwrap();
    let units: Vec<f64> = m.units.iter().map(|u| u.unwrap()).collect();
    let near = |got: f64, want: f64| assert!((got - want).abs() < 0.05, "{got} vs {want}");
    for (got, want) in units.iter().zip([0.0, 61.04, 0.0, 0.0, 0.0]) {
        near(*got, want);
    }
    near(m.compute_util.unwrap(), 61.04);
    near(m.memory_util.unwrap(), 0.0);
    near(m.die_util, 61.04);
    assert!(units.iter().all(|u| m.die_util >= *u));
}

#[test]
fn the_sampler_normalizes_by_the_count_the_parent_passed() {
    let bus = "0000:c1:00.0";
    assert_eq!(sampler_cus(Some(304), None, bus).unwrap(), 304);
    assert_eq!(sampler_cus(Some(304), Some(228), bus).unwrap(), 304);
    assert_eq!(sampler_cus(None, Some(304), bus).unwrap(), 304);
}

#[test]
fn a_sampler_with_no_cu_count_from_the_parent_or_amd_smi_names_the_gpu() {
    let why = sampler_cus(None, None, "0000:c1:00.0").unwrap_err();
    assert_eq!(
        why.to_string(),
        "amd-smi has no CU count for the GPU at 0000:c1:00.0"
    );
}

fn opened(present: bool, status: std::io::Result<String>) -> (Result<Option<Gpu>>, bool) {
    let loaded = std::cell::Cell::new(false);
    let r = open_with(
        0,
        present,
        || status,
        || {
            loaded.set(true);
            Ok(None)
        },
    );
    (r, loaded.get())
}

fn eff(hex: &str) -> std::io::Result<String> {
    Ok(format!("Name:\tx\nCapEff:\t{hex}\n"))
}

#[test]
fn an_amd_gpu_without_either_capability_is_refused_before_any_library_loads() {
    let (r, loaded) = opened(true, eff("0000000000000000"));
    let e = r.err().unwrap().to_string();
    assert!(e.starts_with("Counters need CAP_PERFMON or root"), "{e}");
    assert!(!loaded);
}

#[test]
fn either_capability_lets_the_libraries_load() {
    for hex in ["0000004000000000", "0000000000200000"] {
        let (r, loaded) = opened(true, eff(hex));
        assert!(r.unwrap().is_none() && loaded, "{hex}");
    }
}

#[test]
fn unreadable_or_malformed_status_names_its_input_and_loads_nothing() {
    let cases = [
        (
            Err(std::io::Error::other("denied")),
            "could not read /proc/self/status",
        ),
        (Ok("Name:\tx\n".to_string()), "no CapEff line"),
        (eff("zz"), "CapEff in /proc/self/status is not hex: zz"),
    ];
    for (status, want) in cases {
        let (r, loaded) = opened(true, status);
        let e = r.err().unwrap().to_string();
        assert!(e.contains(want) && !e.contains("root"), "{e}");
        assert!(!loaded);
    }
}

#[test]
fn a_box_with_no_amd_gpu_reads_no_status() {
    let (r, loaded) = opened(false, Err(std::io::Error::other("unread")));
    assert!(r.unwrap().is_none() && loaded);
}
