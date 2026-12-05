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
    let out = render(&lines(&ok_facts()));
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
    let out = render(&l);
    assert!(
        out.contains(
            "  fix:     Add this line to /etc/modprobe.d/nvidia-profiling.conf:\n\
             \x20          options nvidia NVreg_RestrictProfilingToAdminUsers=0\n"
        ),
        "{out}"
    );
}

const DEVELOPER: &str = "/Applications/Xcode.app/Contents/Developer";
const XCTRACE: &str = "xctrace version 27.0 (27A266a)";
const ENABLED: &str = "Developer mode is currently enabled.";
const DISABLED: &str = "Developer mode is currently disabled.";

struct Recorded {
    select: Result<&'static str, &'static str>,
    version: Result<&'static str, &'static str>,
    license: Result<i32, &'static str>,
    mode: Result<&'static str, &'static str>,
}

fn mac() -> Recorded {
    Recorded {
        select: Ok(DEVELOPER),
        version: Ok(XCTRACE),
        license: Ok(0),
        mode: Ok(ENABLED),
    }
}

fn text(r: Result<&'static str, &'static str>) -> Result<String> {
    r.map(String::from).map_err(|e| anyhow::anyhow!(e))
}

fn apple(r: Recorded) -> Vec<Line> {
    use std::os::unix::process::ExitStatusExt;
    let ran = std::cell::Cell::new(false);
    let l = apple_lines(&apple_facts(
        || text(r.select),
        || text(r.version),
        || {
            ran.set(true);
            r.license
                .map(|c| std::process::ExitStatus::from_raw(c << 8))
                .map_err(|e| anyhow::anyhow!(e))
        },
        || text(r.mode),
    ));
    let selected = r.select.is_ok();
    assert_eq!(
        ran.get(),
        selected,
        "the license check runs after xcode-select answers"
    );
    l
}

#[test]
fn a_mac_with_xcode_and_developer_mode_passes() {
    let l = apple(mac());
    assert_eq!(
        texts(&l),
        [
            (
                true,
                "Selected developer directory: /Applications/Xcode.app/Contents/Developer"
            ),
            (true, "xctrace: xctrace version 27.0 (27A266a)"),
            (true, "Xcode license accepted"),
            (true, "Developer Mode on"),
        ]
    );
    assert_eq!(exit_code(&l), ExitCode::SUCCESS);
}

#[test]
fn developer_mode_off_names_its_fix() {
    let l = apple(Recorded {
        mode: Ok(DISABLED),
        ..mac()
    });
    assert_missing(
        &l,
        3,
        "Developer Mode off",
        &["sudo DevToolsSecurity -enable"],
    );
    assert_eq!(exit_code(&l), ExitCode::FAILURE);
}

#[test]
fn developer_mode_with_no_usable_answer_cannot_be_verified() {
    for mode in [
        Ok(""),
        Ok("usage: DevToolsSecurity"),
        Err("exited with status 1"),
    ] {
        let l = apple(Recorded { mode, ..mac() });
        assert_missing(
            &l,
            3,
            "Developer Mode could not be verified (DevToolsSecurity -status gave no answer)",
            &["sudo DevToolsSecurity -enable"],
        );
    }
}

#[test]
fn a_license_exit_status_picks_its_line_and_fix() {
    let cases = [
        (
            69,
            "Xcode license not accepted",
            "sudo xcodebuild -license accept",
        ),
        (1, "Xcode license check failed", "xcodebuild -license check"),
    ];
    for (code, line, fix) in cases {
        let l = apple(Recorded {
            license: Ok(code),
            ..mac()
        });
        assert_missing(&l, 2, line, &[fix]);
    }
    let l = apple(Recorded {
        license: Err("could not run xcodebuild"),
        ..mac()
    });
    assert_missing(
        &l,
        2,
        "Xcode license check failed",
        &["xcodebuild -license check"],
    );
}

#[test]
fn xcode_selected_without_xctrace_still_checks_the_license() {
    let l = apple(Recorded {
        version: Err("exited with status 72"),
        license: Ok(69),
        ..mac()
    });
    assert_eq!(l.len(), 3);
    assert_missing(
        &l,
        0,
        "xctrace isn't available (xcode-select -p gives /Applications/Xcode.app/Contents/Developer): chip counters on Apple need full Xcode",
        &["Install full Xcode"],
    );
    assert_missing(
        &l,
        1,
        "Xcode license not accepted",
        &["sudo xcodebuild -license accept"],
    );
}

#[test]
fn a_failed_xcode_select_leaves_the_license_unchecked() {
    let l = apple(Recorded {
        select: Err("exited with status 2"),
        ..mac()
    });
    assert_missing(
        &l,
        0,
        "couldn't run xcode-select: exited with status 2",
        &["sudo xcode-select -s /Applications/Xcode.app"],
    );
    assert_missing(
        &l,
        1,
        "Xcode license not checked: developer directory unavailable",
        &["Install full Xcode"],
    );
}

#[test]
fn developer_mode_reads_both_recorded_answers() {
    assert_eq!(developer_mode(ENABLED), Some(true));
    assert_eq!(developer_mode(DISABLED), Some(false));
    assert_eq!(developer_mode(""), None);
}

#[test]
fn the_mac_report_has_its_own_title() {
    let out = section("Apple GPU: counters through xctrace", &apple(mac()));
    assert!(
        out.starts_with("Apple GPU: counters through xctrace\n  ok       Selected"),
        "{out}"
    );
}
