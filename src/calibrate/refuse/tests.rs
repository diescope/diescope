use super::*;

fn facts() -> Facts {
    Facts {
        datacenter: false,
        no_fan: false,
        vm_mode: None,
        other_pids: Vec::new(),
        allow_no_fan: false,
        allow_vm: false,
    }
}

fn passthrough() -> Option<String> {
    Some("PassThrough".into())
}

#[test]
fn a_gpu_with_nothing_wrong_loads_without_a_warning() {
    assert_eq!(decide(&facts()), Ok(Vec::new()));
}

#[test]
fn calibrate_refuses_a_datacenter_gpu_that_reports_no_fan() {
    let f = Facts {
        datacenter: true,
        no_fan: true,
        ..facts()
    };
    assert_eq!(
        decide(&f),
        Err("this GPU reports no fan and is a datacenter part, so calibrate won't load it without --allow-no-fan".into())
    );
}

#[test]
fn allow_no_fan_turns_the_refusal_into_a_warning() {
    let f = Facts {
        datacenter: true,
        no_fan: true,
        allow_no_fan: true,
        ..facts()
    };
    assert_eq!(
        decide(&f),
        Ok(vec![
            "--allow-no-fan: loading a datacenter GPU that reports no fan".into()
        ])
    );
}

#[test]
fn a_desktop_gpu_with_no_fan_is_not_refused() {
    let f = Facts {
        no_fan: true,
        ..facts()
    };
    assert_eq!(decide(&f), Ok(Vec::new()));
}

#[test]
fn a_datacenter_gpu_with_a_fan_is_not_refused() {
    let f = Facts {
        datacenter: true,
        ..facts()
    };
    assert_eq!(decide(&f), Ok(Vec::new()));
}

#[test]
fn calibrate_refuses_a_gpu_in_a_vm() {
    let f = Facts {
        vm_mode: passthrough(),
        ..facts()
    };
    assert_eq!(
        decide(&f),
        Err(
            "this GPU runs in a VM (PassThrough), so calibrate won't load it without --allow-vm"
                .into()
        )
    );
}

#[test]
fn allow_vm_turns_the_refusal_into_a_warning() {
    let f = Facts {
        vm_mode: passthrough(),
        allow_vm: true,
        ..facts()
    };
    assert_eq!(
        decide(&f),
        Ok(vec![
            "--allow-vm: loading a GPU in a VM (PassThrough)".into()
        ])
    );
}

#[test]
fn both_flags_give_both_warnings() {
    let f = Facts {
        datacenter: true,
        no_fan: true,
        vm_mode: passthrough(),
        allow_no_fan: true,
        allow_vm: true,
        ..facts()
    };
    assert_eq!(decide(&f).unwrap().len(), 2);
}

#[test]
fn calibrate_refuses_a_gpu_another_process_is_computing_on() {
    let f = Facts {
        other_pids: vec![41, 4242],
        ..facts()
    };
    assert_eq!(
        decide(&f),
        Err("other processes compute on this GPU (pids 41, 4242)".into())
    );
}

#[test]
fn neither_flag_lets_another_process_through() {
    let f = Facts {
        other_pids: vec![7],
        allow_no_fan: true,
        allow_vm: true,
        ..facts()
    };
    assert!(decide(&f).is_err());
}

fn identity(architecture: Option<&str>, cc: Option<(u32, u32)>) -> Identity {
    Identity {
        index: 0,
        name: "Some GPU".into(),
        pci_bus_id: String::new(),
        driver: None,
        architecture: architecture.map(Into::into),
        compute_capability: cc,
        memory_peak: None,
    }
}

#[test]
fn calibrate_refuses_a_turing_gpu() {
    let e = unit_table(&identity(Some("Turing"), Some((7, 5)))).unwrap_err();
    assert_eq!(
        e.to_string(),
        "calibrate has no workloads for Turing; it runs on Ampere, Ada, Hopper and Blackwell"
    );
}

#[test]
fn calibrate_refuses_an_amd_gpu_that_is_not_a_gfx942_naming_it() {
    let e = unit_table(&identity(Some("gfx90c"), None)).unwrap_err();
    assert_eq!(
        e.to_string(),
        "calibrate has no workloads for gfx90c; on AMD it runs on gfx942"
    );
}

#[test]
fn an_mi300x_gets_the_gfx942_table() {
    let mut id = identity(Some("gfx942"), None);
    id.name = "AMD Instinct MI300X".into();
    assert_eq!(unit_table(&id).unwrap(), "gfx942");
}

#[test]
fn every_supported_architecture_gets_its_table() {
    assert!(unit_table(&identity(Some("Ampere"), Some((8, 6)))).is_ok());
    assert!(unit_table(&identity(Some("Blackwell"), Some((12, 0)))).is_ok());
}

#[test]
fn a_gpu_that_reports_no_architecture_is_refused_by_name() {
    let e = unit_table(&identity(None, None)).unwrap_err().to_string();
    assert!(e.starts_with("calibrate has no workloads for this architecture;"));
}

#[test]
fn the_architecture_is_refused_before_a_missing_unit_table_is() {
    let e = unit_table(&identity(Some("Pascal"), None)).unwrap_err();
    assert!(e.to_string().contains("no workloads for Pascal"));
}

#[test]
fn not_supported_and_invalid_arg_say_the_gpu_has_no_fan() {
    assert!(lacks_fan(Err(NvmlError::NotSupported)).unwrap());
    assert!(lacks_fan(Err(NvmlError::InvalidArg)).unwrap());
    assert!(!lacks_fan(Ok(30)).unwrap());
}

#[test]
fn any_other_fan_read_error_is_an_error_naming_the_input() {
    let e = lacks_fan(Err(NvmlError::Unknown)).unwrap_err();
    assert!(e.to_string().contains("fan"));
}

#[test]
fn an_unreadable_virtualization_mode_is_an_error() {
    assert_eq!(vm_mode(Ok(GpuVirtualizationMode::Bare)).unwrap(), None);
    assert_eq!(
        vm_mode(Ok(GpuVirtualizationMode::PassThrough))
            .unwrap()
            .as_deref(),
        Some("PassThrough")
    );
    let e = vm_mode(Err(NvmlError::Unknown)).unwrap_err();
    assert!(e.to_string().contains("VM"));
}

#[test]
fn an_unreadable_process_list_is_an_error() {
    assert_eq!(compute_pids(Ok(vec![3])).unwrap(), vec![3]);
    let e = compute_pids(Err(NvmlError::Unknown)).unwrap_err();
    assert!(e.to_string().contains("processes"));
}

#[test]
fn compute_10_0_and_10_3_are_blackwell_and_7_5_has_no_family() {
    assert_eq!(family((10, 0)), Some("Blackwell"));
    assert_eq!(family((10, 3)), Some("Blackwell"));
    assert_eq!(family((7, 5)), None);
    assert_eq!(family((10, 1)), None);
}
