use super::*;

fn facts() -> Facts {
    Facts {
        nodes: 1,
        access: Line::ok("open"),
        smi: Ok("libamd_smi 26".into()),
    }
}

#[test]
fn a_ready_machine_passes_and_each_failure_names_its_fix() {
    assert!(lines(facts()).iter().all(|l| l.ok));
    let bad = lines(Facts {
        nodes: 0,
        smi: Err("libamd_smi not found".into()),
        ..facts()
    });
    let got: Vec<_> = bad
        .iter()
        .filter(|l| !l.ok)
        .map(|l| l.fix.as_deref())
        .collect();
    assert_eq!(got, [Some(DRIVER), Some(ROCM)]);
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
        if kfd {
            std::fs::write(dev.join("kfd"), "").unwrap();
        }
        if render {
            std::fs::write(dev.join("dri/renderD128"), "").unwrap();
        }
        let line = access(&dev, |p| writable || !p.ends_with("kfd"));
        assert!(line.text.contains(want), "{n}: {line:?}");
    }
    std::fs::remove_dir_all(&root).unwrap();
}
