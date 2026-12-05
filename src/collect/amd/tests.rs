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
fn the_calib_copy_recording_gives_a_die_util_number() {
    let layout = units::layout_for(Some("gfx942"), "AMD Instinct MI300X");
    let samples = rocprof::tests::recorded_samples(include_str!("testdata/calib-copy.csv"), 70.0);
    let (start, end) = (
        samples.iter().map(|s| s.start_ns).min().unwrap(),
        samples.iter().map(|s| s.end_ns).max().unwrap(),
    );
    let summary = crate::metrics::summarize(&layout, &samples, start, end).unwrap();
    assert!(summary.die_util.is_finite());
}
