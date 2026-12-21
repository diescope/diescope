use super::*;

fn ok_facts() -> Facts {
    Facts {
        gpus: Ok(1),
        cupti: CuptiFound::Usable {
            release: "13.3".into(),
            file: "/opt/cuda/lib/libcupti.so.13".into(),
        },
        cupti_min: "13.3".into(),
        params: Some("ResmanDebugLevel: 4294967295\nRmProfilingAdminOnly: 0\n".into()),
        admin: false,
    }
}

fn texts(lines: &[Line]) -> Vec<(bool, &str)> {
    lines.iter().map(|l| (l.ok, l.text.as_str())).collect()
}

fn assert_missing(lines: &[Line], i: usize, text: &str, fix: &[&str]) {
    let l = &lines[i];
    assert!(!l.ok, "line {i} passes: {l:?}");
    assert_eq!(l.text, text, "line {i}");
    let f = l
        .fix
        .as_deref()
        .unwrap_or_else(|| panic!("line {i} has no fix"));
    for w in fix {
        assert!(f.contains(w), "line {i}'s fix lacks \"{w}\": {f}");
    }
}

#[test]
fn a_machine_with_everything_passes() {
    let l = lines(&ok_facts());
    assert_eq!(
        texts(&l),
        [
            (true, "GPUs detected through NVML: 1"),
            (true, "libcupti 13.3 (/opt/cuda/lib/libcupti.so.13)"),
            (true, "Counters open to non-admin users"),
        ]
    );
    assert_eq!(exit_code(&l), ExitCode::SUCCESS);
}

#[test]
fn each_missing_piece_names_its_fix() {
    let l = lines(&Facts {
        gpus: Err("no NVIDIA GPU found (the NVIDIA driver is not loaded)".into()),
        cupti: CuptiFound::TooOld {
            release: "12.8".into(),
            file: "/usr/local/cuda/lib64/libcupti.so".into(),
        },
        params: Some("RmProfilingAdminOnly: 1\n".into()),
        ..ok_facts()
    });
    assert_missing(
        &l,
        0,
        "no NVIDIA GPU found (the NVIDIA driver is not loaded)",
        &["Install the NVIDIA driver"],
    );
    assert_missing(
        &l,
        1,
        "libcupti 12.8 found (/usr/local/cuda/lib64/libcupti.so); Diescope needs 13.3 or newer",
        &[
            "CUDA 13.3 or newer",
            "curl -L https://developer.download.nvidia.com/compute/cuda/redist/cuda_cupti/linux-x86_64/cuda_cupti-linux-x86_64-13.3.75-archive.tar.xz | tar -xJ",
            "pip install --target ~/.local/share/diescope/cupti 'nvidia-cuda-cupti==13.3.*'",
            "DIESCOPE_CUPTI=/path/to/libcupti.so.13",
        ],
    );
    assert_missing(
        &l,
        2,
        "Counters restricted to admin users",
        &[
            "options nvidia NVreg_RestrictProfilingToAdminUsers=0",
            "sudo setcap cap_sys_admin+ep \"$(command -v diescope)\"",
            "sudo \"$(command -v diescope)\" run",
        ],
    );
    assert_eq!(exit_code(&l), ExitCode::FAILURE);
}

#[test]
fn no_libcupti_at_all_says_so() {
    let l = lines(&Facts {
        cupti: CuptiFound::Missing,
        ..ok_facts()
    });
    assert_missing(
        &l,
        1,
        "libcupti not found",
        &["curl -L", "pip install --target"],
    );
}

#[test]
fn no_gpu_found_is_a_failure() {
    let l = lines(&Facts {
        gpus: Ok(0),
        ..ok_facts()
    });
    assert_missing(&l, 0, "No GPU detected through NVML", &["NVIDIA driver"]);
}

/// A process with `CAP_SYS_ADMIN`, which root has and a binary given the capability has,
/// reads counters whatever the driver's setting says, so the check passes for it and says
/// why.
#[test]
fn an_admin_process_has_counter_access_whatever_the_driver_says() {
    let l = lines(&Facts {
        params: Some("RmProfilingAdminOnly: 1\n".into()),
        admin: true,
        ..ok_facts()
    });
    assert_eq!(
        texts(&l)[2],
        (true, "Counters open: this process has CAP_SYS_ADMIN")
    );
}

/// `CAP_SYS_ADMIN` is bit 21 of the effective set in /proc/self/status. Root in a container
/// that dropped it has the other bits and not this one.
#[test]
fn cap_sys_admin_is_bit_21_of_the_effective_set() {
    let status =
        |eff: &str| format!("Name:\tdiescope\nCapPrm:\t0000000000000000\nCapEff:\t{eff}\n");
    assert!(has_cap_sys_admin(&status("000001ffffffffff")));
    assert!(has_cap_sys_admin(&status("0000000000200000")));
    assert!(!has_cap_sys_admin(&status("0000000000000000")));
    assert!(!has_cap_sys_admin(&status("00000000a80425fb")));
    assert!(!has_cap_sys_admin("Name:\tdiescope\n"));
    assert!(!has_cap_sys_admin("CapEff:\tnot hex\n"));
}

#[test]
fn profiling_that_cannot_be_verified_fails() {
    for params in [None, Some("ResmanDebugLevel: 1\n".to_string())] {
        let l = lines(&Facts {
            params,
            ..ok_facts()
        });
        assert_missing(
            &l,
            2,
            "Non-admin counter access could not be verified",
            &["NVreg_RestrictProfilingToAdminUsers=0"],
        );
    }
}

#[test]
fn profiling_text() {
    assert_eq!(profiling_open("RmProfilingAdminOnly: 0\n"), Some(true));
    assert_eq!(
        profiling_open("A: 1\nRmProfilingAdminOnly: 1\n"),
        Some(false)
    );
    assert_eq!(profiling_open("A: 1\n"), None);
}

#[test]
fn output_and_exit_codes() {
    let out = render(NVIDIA, &lines(&ok_facts()));
    assert_eq!(
        out,
        "NVIDIA GPU: counters through CUPTI\n\
         \x20 ok       GPUs detected through NVML: 1\n\
         \x20 ok       libcupti 13.3 (/opt/cuda/lib/libcupti.so.13)\n\
         \x20 ok       Counters open to non-admin users\n"
    );
}

#[test]
fn a_multi_line_fix_is_indented_under_its_first_line() {
    let l = lines(&Facts {
        params: Some("RmProfilingAdminOnly: 1\n".into()),
        ..ok_facts()
    });
    let out = render(NVIDIA, &l);
    assert!(
        out.contains(
            "  fix:     Add this line to /etc/modprobe.d/nvidia-profiling.conf:\n\
             \x20          options nvidia NVreg_RestrictProfilingToAdminUsers=0\n"
        ),
        "{out}"
    );
}

#[test]
fn sections_follow_the_drivers_present() {
    use Vendor::*;
    for (found, want) in [
        ((false, true, false), vec![Amd]),
        ((false, false, true), vec![Apple]),
        ((true, true, true), vec![Nvidia, Amd, Apple]),
        ((false, false, false), vec![Nvidia]),
    ] {
        assert_eq!(vendors(found.0, found.1, found.2), want);
    }
}

#[test]
fn two_sections_print_in_turn_and_one_failure_fails_the_run() {
    let (ok, bad) = ([Line::ok("a")], [Line::missing("b", "fix b")]);
    let out = render("One", &ok) + &render("Two", &bad);
    assert_eq!(
        out,
        "One\n  ok       a\nTwo\n  missing  b\n  fix:     fix b\n"
    );
    assert_eq!(exit_code(ok.iter().chain(&bad)), ExitCode::FAILURE);
}

#[test]
fn a_failed_detection_is_an_error_not_presence() {
    let none = |e: &anyhow::Error| e.to_string() == "none";
    assert_eq!(
        presence::<()>(Err(anyhow::anyhow!("none")), none).unwrap(),
        None
    );
    assert!(presence(Ok(()), none).unwrap().is_some());
    let e = presence::<()>(Err(anyhow::anyhow!("couldn't load libIOReport")), none);
    assert!(format!("{:#}", e.unwrap_err()).contains("libIOReport"));
}
