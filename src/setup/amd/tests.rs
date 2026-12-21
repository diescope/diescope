use super::*;

fn facts() -> Facts {
    Facts {
        nodes: 1,
        access: Line::ok("open"),
        smi: Ok("libamd_smi 26".into()),
        gpus: vec![Line::ok("GPU 0")],
        sdk: Ok("rocprofiler-sdk 1".into()),
        hsa: Ok("hsa".into()),
        status: "CapEff:\t0000004000000000\n".into(),
    }
}

#[test]
fn a_ready_machine_passes_and_each_failure_names_its_fix() {
    assert!(lines(facts()).iter().all(|l| l.ok));
    let bad = lines(Facts {
        nodes: 0,
        smi: Err("libamd_smi not found".into()),
        sdk: Err("sdk: libdw.so.1".into()),
        hsa: Err("hsa".into()),
        status: String::new(),
        ..facts()
    });
    let fixes = [DRIVER, ROCM, SDK, SDK, CAP_FIX];
    let missing = bad.iter().filter(|l| !l.ok);
    assert_eq!(missing.count(), fixes.len());
    for (l, fix) in bad.iter().filter(|l| !l.ok).zip(fixes) {
        assert_eq!(l.fix.as_deref(), Some(fix));
    }
}

#[test]
fn access_has_four_outcomes() {
    let root = std::env::temp_dir().join(format!("diescope-amd-{}", std::process::id()));
    for (n, (kfd, render, writable, want)) in [
        (false, true, true, "kfd does not exist"),
        (true, false, true, "renderD* does not exist"),
        (true, true, true, "are open"),
        (true, true, false, "kfd is not writable"),
    ]
    .into_iter()
    .enumerate()
    {
        let dev = root.join(n.to_string());
        std::fs::create_dir_all(dev.join("dri")).unwrap();
        kfd.then(|| std::fs::write(dev.join("kfd"), ""))
            .transpose()
            .unwrap();
        render
            .then(|| std::fs::write(dev.join("dri/renderD128"), ""))
            .transpose()
            .unwrap();
        let line = access(&dev, |p| writable || !p.ends_with("kfd"));
        assert!(line.text.contains(want), "{n}: {line:?}");
    }
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_table_check_fails_on_no_gpus_or_one_refusal() {
    let (none, one, ok) = (vec![], vec![None, Some("no table".into())], vec![None]);
    assert_eq!(table(none).text, "libamd_smi lists no GPU");
    assert_eq!(table(one).text, "no table");
    assert!(table(ok).ok);
}
