use super::*;

fn facts() -> Facts {
    Facts {
        smi: Ok(Some(("26.2.2".into(), 8))),
        sdk: Ok("1.1.0".into()),
        kfd_gpus: 8,
    }
}

fn texts(lines: &[Line]) -> Vec<(bool, &str)> {
    lines.iter().map(|l| (l.ok, l.text.as_str())).collect()
}

#[test]
fn a_machine_with_every_piece_passes() {
    let l = lines(&facts()).unwrap();
    assert_eq!(
        texts(&l),
        [
            (true, "GPUs detected through amd-smi 26.2.2: 8"),
            (true, "rocprofiler-sdk 1.1.0"),
            (true, "KFD topology: 8 GPU nodes"),
        ]
    );
}

#[test]
fn a_machine_with_no_amd_gpu_has_no_section() {
    for smi in [Ok(None), Ok(Some(("26.2.2".into(), 0)))] {
        let none = Facts {
            smi,
            kfd_gpus: 0,
            ..facts()
        };
        assert!(lines(&none).is_none());
    }
}

#[test]
fn an_unsupported_amd_smi_on_a_machine_with_no_amd_gpu_has_no_section() {
    let smi = Err("libamd_smi 27 isn't supported; checked: 25, 26".into());
    let none = Facts {
        smi,
        sdk: Err("rocprofiler-sdk not found".into()),
        kfd_gpus: 0,
    };
    assert!(lines(&none).is_none());
}

#[test]
fn a_populated_topology_without_libamd_smi_reports_it_with_the_fix() {
    let smi = Ok(None);
    let l = lines(&Facts { smi, ..facts() }).unwrap();
    assert!(!l[0].ok);
    assert_eq!(l[0].text, "libamd_smi isn't installed or can't be loaded");
    assert!(l[0].fix.as_deref().unwrap().contains("ROCm 7.2"));
    assert_eq!(texts(&l)[2], (true, "KFD topology: 8 GPU nodes"));
}

#[test]
fn a_populated_topology_that_amd_smi_does_not_list_is_missing() {
    let smi = Ok(Some(("26.2.2".into(), 0)));
    let l = lines(&Facts { smi, ..facts() }).unwrap();
    assert_eq!(
        texts(&l)[0],
        (false, "amd-smi 26.2.2 lists no GPU, though KFD does")
    );
}

#[test]
fn an_amd_smi_major_outside_the_checked_ones_is_missing_with_its_version() {
    let smi = Err("libamd_smi 27 isn't supported; checked: 25, 26\nmore".into());
    let l = lines(&Facts { smi, ..facts() }).unwrap();
    assert!(!l[0].ok);
    assert_eq!(l[0].text, "libamd_smi 27 isn't supported; checked: 25, 26");
    assert!(l[0].fix.as_deref().unwrap().contains("ROCm 7.2"));
}

#[test]
fn an_untested_sdk_and_an_empty_topology_are_missing() {
    let sdk = Err("rocprofiler-sdk 1.4.2 isn't supported; checked: 1.1.0".into());
    let l = lines(&Facts {
        sdk,
        kfd_gpus: 0,
        ..facts()
    })
    .unwrap();
    assert_eq!(
        texts(&l)[1..],
        [
            (
                false,
                "rocprofiler-sdk 1.4.2 isn't supported; checked: 1.1.0"
            ),
            (
                false,
                "KFD lists no GPU (/sys/class/kfd/kfd/topology/nodes)"
            ),
        ]
    );
}
