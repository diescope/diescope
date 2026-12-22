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
fn a_device_id_outside_the_table_is_refused() {
    for (name, arch, id) in [
        ("AMD Instinct MI300A", "gfx942", 0x74a0),
        ("AMD Instinct MI300X", "gfx942", 0x74a2),
        ("AMD Radeon RX 7900", "gfx1100", 0x744c),
    ] {
        assert_eq!(
            refusal(Some(arch), name, Some(id)).unwrap(),
            format!(
                "no AMD counter table for {name}; PCI device ID: {id:#06x}; \
                 table: 0x74a1, 0x74b5, 0x74a5, 0x74b9, 0x75a3, 0x75b3"
            )
        );
    }
}

#[test]
fn the_device_id_picks_the_row_and_the_target_checks_it() {
    for id in [0x74a1, 0x74b5, 0x74a5, 0x74b9] {
        assert!(refusal(Some("gfx942"), "AMD Radeon Graphics", Some(id)).is_none());
    }
    assert_eq!(
        refusal(Some("gfx950"), "AMD Instinct MI325X", Some(0x74b9)).unwrap(),
        "PCI device ID 0x74b9 is an MI325X (gfx942), but the driver reports gfx950"
    );
    for id in [0x75a3, 0x75b3] {
        assert!(refusal(Some("gfx950"), "AMD Radeon Graphics", Some(id)).is_none());
    }
    assert!(refusal(Some("gfx942"), "AMD Instinct MI325X", Some(0x75b3)).is_some());
    assert!(refusal(Some("gfx942"), "AMD Instinct MI300X", None)
        .unwrap()
        .contains("couldn't read"));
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

#[test]
fn an_amd_gpu_is_refused_before_any_library_loads_without_a_capability() {
    let eff = |hex: &str| Ok(format!("CapEff:\t{hex}\n"));
    let denied = || Err(std::io::Error::other("denied"));
    let cases = [
        (true, eff("0000000000000000"), true),
        (true, denied(), true),
        (true, eff("0000004000000000"), false),
        (true, eff("0000000000200000"), false),
        (false, denied(), false),
    ];
    for (kfd, status, refused) in cases {
        let loaded = std::cell::Cell::new(false);
        let load = || {
            loaded.set(true);
            Ok(None)
        };
        let r = open_with(0, kfd, || status, load);
        assert_eq!((r.is_err(), loaded.get()), (refused, !refused));
    }
}
