use super::*;

fn mi300x() -> Listed {
    Listed {
        index: 0,
        name: "AMD Instinct MI300X VF".into(),
        architecture: Some("gfx942".into()),
        device_id: Some(0x74a1),
    }
}

fn ok_facts() -> Facts {
    Facts {
        nodes: 1,
        access: Access::Open,
        hsa: Ok(()),
        smi: Ok(("26.2.2".into(), vec![mi300x()])),
        sdk: Ok("1.1.0".into()),
        perfmon: true,
        admin: false,
    }
}

fn texts(lines: &[Line]) -> Vec<(bool, &str)> {
    lines.iter().map(|l| (l.ok, l.text.as_str())).collect()
}

fn fix(l: &Line) -> &str {
    l.fix.as_deref().expect("a fix")
}

#[test]
fn an_mi300x_with_everything_passes() {
    let l = lines(&ok_facts());
    assert_eq!(
        texts(&l),
        [
            (true, "GPUs in the amdgpu driver's topology: 1"),
            (true, "/dev/kfd and /dev/dri/renderD* are open to this user"),
            (true, "libamd_smi 26.2.2"),
            (true, "GPU 0: AMD Instinct MI300X VF, counter table: MI300X"),
            (true, "rocprofiler-sdk 1.1.0"),
            (true, "libhsa-runtime64 loads"),
            (true, "Counters open: this process has CAP_PERFMON"),
        ]
    );
}

#[test]
fn each_missing_amd_piece_names_its_fix() {
    let l = lines(&Facts {
        nodes: 0,
        access: Access::Denied("/dev/kfd".into()),
        smi: Err("libamd_smi not found; tried libamd_smi.so.26: no such file".into()),
        sdk: Err(
            "librocprofiler-sdk not found; tried librocprofiler-sdk.so.1: libdw.so.1: cannot open"
                .into(),
        ),
        hsa: Err("libhsa-runtime64 not found; tried libhsa-runtime64.so.1: no such file".into()),
        perfmon: false,
        ..ok_facts()
    });
    assert!(!l[0].ok && fix(&l[0]).contains("amdgpu driver"));
    assert_eq!(l[1].text, "/dev/kfd is not writable by this user");
    assert!(fix(&l[1]).contains("sudo usermod -a -G render,video \"$USER\""));
    assert!(l[2]
        .text
        .starts_with("libamd_smi not found; tried libamd_smi.so.26"));
    assert!(fix(&l[2]).contains("ROCm 6.4") && fix(&l[2]).contains("ROCM_PATH"));
    assert!(l[3].text.contains("librocprofiler-sdk.so.1: libdw.so.1"));
    assert!(fix(&l[3]).contains("elfutils") && fix(&l[3]).contains("ROCM_PATH"));
    assert!(l[4].text.starts_with("libhsa-runtime64 not found; tried"));
    assert!(fix(&l[4]).contains("ROCM_PATH"));
    assert!(l[5].text.starts_with("Counters need CAP_PERFMON or root"));
    assert!(fix(&l[5]).contains("sudo \"$(command -v diescope)\" run"));
    assert!(l
        .iter()
        .all(|l| !l.fix.as_deref().unwrap_or("").contains("setcap")));
    assert!(l.iter().all(|l| !l.text.contains("perf_event_paranoid")));
}

#[test]
fn cap_sys_admin_also_opens_counters() {
    let l = lines(&Facts {
        perfmon: false,
        admin: true,
        ..ok_facts()
    });
    assert_eq!(l[6].text, "Counters open: this process has CAP_SYS_ADMIN");
}

#[test]
fn a_gpu_without_a_table_has_no_fix_to_run() {
    let other = Listed {
        name: "AMD Instinct MI250X".into(),
        architecture: Some("gfx90a".into()),
        device_id: Some(0x740c),
        ..mi300x()
    };
    let wrong_id = Listed {
        device_id: Some(0x74a0),
        ..mi300x()
    };
    for g in [other, wrong_id] {
        let l = table_line(&g);
        assert!(!l.ok);
        assert!(l.text.contains("no AMD counter table for"), "{}", l.text);
        assert!(fix(&l).starts_with("none:"));
    }
}

#[test]
fn a_failure_to_list_the_gpus_is_the_libraries_line() {
    let l = lines(&Facts {
        smi: Err("libamd_smi 24 isn't supported; checked: 25, 26\ndetail".into()),
        ..ok_facts()
    });
    assert_eq!(l[2].text, "libamd_smi 24 isn't supported; checked: 25, 26");
}

struct Dev(PathBuf);

impl Dev {
    fn new(tag: &str) -> Dev {
        let d = std::env::temp_dir().join(format!("diescope-dev-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dev(d)
    }

    fn file(&self, rel: &str) {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "").unwrap();
    }
}

impl Drop for Dev {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn absent(a: Access) -> String {
    match a {
        Access::Absent(why) => why,
        other => panic!("{other:?}"),
    }
}

#[test]
fn devices_that_exist_and_open_pass() {
    let d = Dev::new("open");
    d.file("kfd");
    d.file("dri/renderD128");
    d.file("dri/card0");
    assert_eq!(access(&d.0, |_| true), Access::Open);
}

#[test]
fn a_device_this_user_cannot_write_is_named() {
    let d = Dev::new("denied");
    d.file("kfd");
    d.file("dri/renderD128");
    let render = d.0.join("dri/renderD128");
    let got = access(&d.0, |p| p != render);
    assert_eq!(got, Access::Denied(render.display().to_string()));
}

#[test]
fn a_missing_kfd_names_it() {
    let d = Dev::new("nokfd");
    d.file("dri/renderD128");
    assert!(absent(access(&d.0, |_| true)).ends_with("/kfd does not exist"));
}

#[test]
fn an_absent_dri_folder_is_named_not_passed() {
    let d = Dev::new("nodri");
    d.file("kfd");
    let why = absent(access(&d.0, |_| true));
    assert!(
        why.starts_with("couldn't list ") && why.contains("/dri"),
        "{why}"
    );
}

#[test]
fn a_dri_folder_with_no_render_node_is_named_not_passed() {
    let d = Dev::new("norender");
    d.file("kfd");
    d.file("dri/card0");
    assert!(absent(access(&d.0, |_| true)).ends_with("/dri has no renderD* devices"));
}

/// Topology as the kfd tests carry it (MI300X); CapEff built with bit 38 set.
#[test]
fn the_probe_reads_topology_and_capabilities_from_its_inputs() {
    let d = Dev::new("probe");
    d.file("kfd");
    d.file("dri/renderD128");
    let nodes = d.0.join("nodes");
    for (n, props) in [
        (
            0,
            "cpu_cores_count 26\nsimd_count 0\nlocation_id 0\ndomain 0\n",
        ),
        (
            1,
            "simd_count 1216\nlocation_id 65280\ndomain 0\nunique_id 2712737904512120212\n",
        ),
    ] {
        std::fs::create_dir_all(nodes.join(n.to_string())).unwrap();
        std::fs::write(nodes.join(n.to_string()).join("properties"), props).unwrap();
    }
    let f = probe_from(
        &nodes,
        &d.0,
        "Name:\tdiescope\nCapEff:\t0000004000000000\n",
        |_| true,
    );
    assert_eq!(
        (f.nodes, f.access, f.perfmon, f.admin),
        (1, Access::Open, true, false)
    );
}

#[test]
fn a_library_that_does_not_load_keeps_its_load_error() {
    let e = loaded(&["libdiescope-nope.so.9"]).unwrap_err();
    assert!(
        e.starts_with("libdiescope-nope not found; tried libdiescope-nope.so.9: "),
        "{e}"
    );
}

#[test]
fn run_refuses_without_either_capability_in_setups_words() {
    let status = |eff: &str| format!("CapEff:\t{eff}\n");
    let e = counters_closed(&status("0000000000000000")).unwrap_err();
    let l = lines(&Facts {
        perfmon: false,
        admin: false,
        ..ok_facts()
    });
    let missing = l.iter().find(|l| !l.ok).unwrap();
    assert_eq!(e.to_string(), format!("{}: {}", missing.text, fix(missing)));
    assert!(counters_closed(&status("00000000a80425fb")).is_err());
    assert!(counters_closed(&status("0000004000000000")).is_ok());
    assert!(counters_closed(&status("0000000000200000")).is_ok());
}
