use super::convert::*;
use super::device::*;
use super::*;
use crate::collect::{DeviceSource, Identity, UtilSource, UtilSpan};
use std::cell::RefCell;

/// Recorded readings: (`CLOCK_REALTIME` ns, `gfx_activity`) of amd-smi's polls over a run
/// of a known FP32 FMA load on an MI300X, one per `gpu_util.csv` row (at the row's end).
fn recorded() -> Option<Vec<(u64, u32)>> {
    let run = crate::fixtures::Capture::open(crate::env::AMD_RUN_DIR)?;
    let csv = run.read("gpu_util.csv");
    Some(
        csv.lines()
            .skip(1)
            .map(|l| {
                let f: Vec<&str> = l.split(',').collect();
                let t: f64 = f[1].parse().unwrap();
                (1_791_258_370 * S + (t * 1e9) as u64, f[2].parse().unwrap())
            })
            .collect(),
    )
}

/// Replays one reading per call, as amd-smi gave them.
struct Replay(RefCell<std::vec::IntoIter<Option<f64>>>);

impl Readings for Replay {
    fn gfx_activity(&self) -> Option<f64> {
        self.0.borrow_mut().next().flatten()
    }
}

fn device(values: Vec<Option<f64>>) -> AmdSmiDevice<Replay> {
    device_on(values, "26.2.2")
}

fn device_on(values: Vec<Option<f64>>, version: &str) -> AmdSmiDevice<Replay> {
    let ident = Identity {
        index: 0,
        name: "AMD Instinct MI300X".into(),
        pci_bus_id: bus_id(0xfeed << 16 | 0xab << 8 | 0x0c << 3 | 0x3),
        driver: None,
        architecture: arch_name(0x942),
        compute_capability: None,
        memory_peak: None,
    };
    AmdSmiDevice::with(
        Replay(RefCell::new(values.into_iter())),
        ident,
        Some(0x74b5),
        version.into(),
    )
}

const S: u64 = 1_000_000_000;

fn book(polls: &[(u64, Option<f64>)]) -> Vec<UtilSpan> {
    let mut book = PollBook::default();
    let mut out = Vec::new();
    for &(t, v) in polls {
        book.book(t, v, &mut out);
    }
    out
}

#[test]
#[ignore = "needs DIESCOPE_AMD_RUN_DIR: a recorded MI300X run folder"]
fn gpu_util_comes_from_amd_smis_polls() {
    let Some(rec) = recorded() else {
        return;
    };
    let mut dev = device(rec.iter().map(|r| Some(f64::from(r.1))).collect());
    let mut spans = Vec::new();
    for (t, _) in &rec {
        dev.read_util(*t, &mut spans);
    }
    assert_eq!(
        spans.len(),
        rec.len() - 1,
        "one span per poll after the first"
    );
    assert!(spans
        .iter()
        .all(|s| s.source == UtilSource::Polls && s.is_usable()));
    assert!(spans.windows(2).all(|w| w[0].end_ns == w[1].start_ns));
    assert_eq!(dev.util_source(), UtilSource::Polls);
    assert_eq!(dev.util_label(UtilSource::Polls), "amdsmi-polls");
    assert!(dev.util_reaches(rec.last().unwrap().0));
    assert!(!dev.util_reaches(rec.last().unwrap().0 + 1));
}

#[test]
fn a_poll_covers_at_most_1_s_before_it() {
    let s = book(&[
        (S, Some(1.0)),
        (S + S / 20, Some(2.0)),
        (4 * S + S / 20, Some(3.0)),
    ]);
    let spans: Vec<_> = s.iter().map(|s| (s.start_ns, s.end_ns)).collect();
    assert_eq!(
        spans,
        [(S, S + S / 20), (3 * S + S / 20, 4 * S + S / 20)],
        "the first poll books nothing: it has no start"
    );
}

#[test]
fn a_failed_poll_leaves_a_gap() {
    let s = book(&[(S, Some(1.0)), (S + S / 10, None), (S + S / 5, Some(2.0))]);
    assert_eq!(s.len(), 1);
    assert_eq!((s[0].start_ns, s[0].end_ns), (S + S / 10, S + S / 5));
}

#[test]
fn the_identity_is_amd_smis() {
    let dev = device(Vec::new());
    assert_eq!(dev.identity().architecture.as_deref(), Some("gfx942"));
    assert_eq!(dev.identity().pci_bus_id, "feed:ab:0c.3");
    assert_eq!(dev.device_id(), Some(0x74b5));
    assert_eq!(dev.compute_holders(), None);
}

#[test]
fn amd_smis_not_available_marks_read_as_none() {
    assert_eq!(percent(55), Some(55.0));
    assert_eq!(percent(NA_PERCENT), None);
    assert_eq!(percent(u32::MAX), None);
    assert_eq!(percent(101), None);
    assert_eq!(arch_name(u64::MAX), None);
    assert_eq!(arch_name(0), None);
}

#[test]
fn text_stops_at_the_terminator_or_the_buffer() {
    let mut buf = [0 as c_char; 8];
    for (i, b) in b"MI300".iter().enumerate() {
        buf[i] = *b as c_char;
    }
    assert_eq!(text(&buf), "MI300");
    assert_eq!(text(&[b'a' as c_char; 4]), "aaaa");
}

#[test]
fn the_version_layout_follows_the_year_rule() {
    let v = |year_or_major, words| Version {
        year_or_major,
        words,
        _build: std::ptr::null(),
    };
    assert_eq!(
        lib_version(&v(25, [6, 4, 0])),
        (6, 4, 0),
        "25 has a year first"
    );
    assert_eq!(lib_version(&v(26, [2, 2, 9])), (26, 2, 2));
    assert_eq!(lib_version(&v(27, [2, 0, 0])), (27, 2, 0));
}

/// What the fake `libamd_smi` answers, and what it was asked, per test thread.
#[derive(Default)]
struct Fake {
    version: (u32, [u32; 3]),
    version_status: Status,
    init_status: Status,
    /// The handle (1-based) whose BDF read fails, if any.
    bdf_fails_at: Option<usize>,
    bdfs: Vec<u64>,
    inits: u32,
    shutdowns: u32,
    sockets_status: Status,
    processors_status: Status,
    asic_status: Option<Status>,
    driver_status: Option<Status>,
    activity_status: Option<Status>,
    bdf_calls: u32,
    processor_calls: u32,
}

thread_local! {
    static FAKE: RefCell<Fake> = RefCell::new(Fake::default());
}

fn fake<T>(f: impl FnOnce(&mut Fake) -> T) -> T {
    FAKE.with(|c| f(&mut c.borrow_mut()))
}

unsafe extern "C" fn f_init(_: u64) -> Status {
    fake(|f| {
        f.inits += 1;
        f.init_status
    })
}
unsafe extern "C" fn f_shut_down() -> Status {
    fake(|f| f.shutdowns += 1);
    SUCCESS
}
unsafe extern "C" fn f_version(v: *mut Version) -> Status {
    fake(|f| {
        unsafe { (*v).year_or_major = f.version.0 };
        unsafe { (*v).words = f.version.1 };
        f.version_status
    })
}
unsafe extern "C" fn f_status_text(_: Status, out: *mut *const c_char) -> Status {
    unsafe { *out = c"fake failure".as_ptr() };
    SUCCESS
}
unsafe extern "C" fn f_sockets(n: *mut u32, p: *mut Handle) -> Status {
    let status = fake(|f| f.sockets_status);
    if status != SUCCESS {
        return status;
    }
    unsafe {
        *n = 1;
        if !p.is_null() {
            *p = 0x1000 as Handle;
        }
    }
    SUCCESS
}
unsafe extern "C" fn f_processors(_: Handle, n: *mut u32, p: *mut Handle) -> Status {
    let status = fake(|f| {
        f.processor_calls += 1;
        f.processors_status
    });
    if status != SUCCESS {
        return status;
    }
    let count = fake(|f| f.bdfs.len());
    unsafe {
        *n = count as u32;
        if !p.is_null() {
            for i in 0..count {
                *p.add(i) = (i + 1) as Handle;
            }
        }
    }
    SUCCESS
}
unsafe extern "C" fn f_bdf(h: Handle, out: *mut u64) -> Status {
    let i = h as usize;
    fake(|f| {
        f.bdf_calls += 1;
        if f.bdf_fails_at == Some(i) {
            return 1;
        }
        unsafe { *out = f.bdfs[i - 1] };
        SUCCESS
    })
}
unsafe extern "C" fn f_asic(_: Handle, _: *mut AsicInfo) -> Status {
    fake(|f| f.asic_status.unwrap_or(1))
}
unsafe extern "C" fn f_driver(_: Handle, _: *mut DriverInfo) -> Status {
    fake(|f| f.driver_status.unwrap_or(1))
}
unsafe extern "C" fn f_activity(_: Handle, _: *mut EngineUsage) -> Status {
    fake(|f| f.activity_status.unwrap_or(1))
}

pub(super) fn fake_smi() -> Smi {
    Smi {
        _lib: None,
        init: f_init,
        shut_down: f_shut_down,
        status_text: f_status_text,
        sockets: f_sockets,
        processors: f_processors,
        bdf: f_bdf,
        asic: f_asic,
        driver: f_driver,
        activity: f_activity,
        metrics: None,
        temp: None,
        lib_version: (0, 0, 0),
        calls: Mutex::new(()),
        gpus: Vec::new(),
    }
}

fn start(f: impl FnOnce(&mut Fake)) -> Result<Option<Smi>> {
    fake(f);
    let mut smi = fake_smi();
    smi.lib_version = check_version(f_version, Some(smi.status_text))?;
    smi.start()
}

#[test]
fn libraries_25_and_26_start_and_say_their_version() {
    let s = start(|f| {
        f.version = (26, [2, 2, 0]);
        f.bdfs = vec![0x300, 0x100, 0x200];
    })
    .unwrap()
    .unwrap();
    assert_eq!(s.version_text(), "26.2.2");
    let order: Vec<u64> = s.gpus.iter().map(|g| g.0).collect();
    assert_eq!(order, [0x100, 0x200, 0x300], "in bus order");
    let s = start(|f| {
        f.version = (25, [25, 1, 3]);
        f.bdfs = vec![1];
    })
    .unwrap()
    .unwrap();
    assert_eq!(s.version_text(), "25.1.3");
}

#[test]
fn the_versions_the_feature_accepts_start() {
    for (major, words, text) in [
        (25, [25, 1, 0], "25.1.0"),
        (26, [0, 0, 0], "26.0.0"),
        (26, [2, 2, 0], "26.2.2"),
        (27, [2, 0, 0], "27.2.0"),
    ] {
        let s = start(|f| {
            f.version = (major, words);
            f.bdfs = vec![1];
        })
        .unwrap()
        .unwrap();
        assert_eq!(s.version_text(), text);
    }
}

#[test]
fn a_library_that_cannot_report_its_version_is_refused() {
    let e = start(|f| f.version_status = NOT_INIT).err().unwrap();
    assert!(e
        .to_string()
        .starts_with("libamd_smi is older than ROCm 6.4"));
    assert_eq!(fake(|f| f.inits), 0, "never initialized");
}

#[test]
fn the_unversioned_name_comes_first_in_each_place_rocm_path_then_linker_then_prefix() {
    let names = crate::collect::rocm_candidates(SMI_NAMES, Some("/x"));
    assert_eq!(names[0], "/x/lib/libamd_smi.so");
    assert_eq!(names[1], "/x/lib/libamd_smi.so.27");
    assert_eq!(names[3], "/x/lib/libamd_smi.so.25");
    assert_eq!(names[4], "libamd_smi.so");
    assert_eq!(names[5], "libamd_smi.so.27");
    assert_eq!(names[8], "/opt/rocm/lib/libamd_smi.so");
    assert_eq!(names[11], "/opt/rocm/lib/libamd_smi.so.25");
    assert_eq!(crate::collect::rocm_candidates(SMI_NAMES, None).len(), 8);
}

/// `pick` reports NVML's error when no AMD GPU is there, and the AMD loader's when one is.
#[test]
fn a_missing_library_names_amd_only_where_an_amd_gpu_is_present() {
    let names = vec!["libdiescope-absent.so.27".to_string()];
    let pick = |amd_gpu| {
        crate::collect::pick::<()>(
            Err(anyhow::anyhow!("NVML failed")),
            || Ok(None),
            || open_lib(&names, amd_gpu).map(|_| None),
        )
        .err()
        .unwrap()
        .to_string()
    };
    assert_eq!(pick(None), "NVML failed");
    let e = pick(Some(false));
    assert!(
        e.starts_with(
            "libamd_smi not found; /dev/kfd is missing; tried libdiescope-absent.so.27: "
        ),
        "{e}"
    );
    assert!(e.contains("dlopen failed"), "{e}");
    assert!(pick(Some(true)).contains("/dev/kfd is present"));
}

#[test]
fn an_amd_display_device_on_the_pci_bus_is_an_amd_gpu_without_kfd() {
    let root = std::env::temp_dir().join(format!("diescope-pci-{}", std::process::id()));
    let nokfd = root.join("no-kfd");
    let dev = |name: &str, vendor: &str, class: &str| {
        let d = root.join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("vendor"), format!("{vendor}\n")).unwrap();
        std::fs::write(d.join("class"), format!("{class}\n")).unwrap();
    };
    dev("0000:01:00.0", "0x10de", "0x030000");
    dev("0000:02:00.0", "0x1002", "0x040300");
    assert_eq!(
        amd_gpu_present(&nokfd, &root),
        None,
        "NVIDIA, and AMD audio"
    );
    dev("0000:03:00.0", "0x1002", "0x038000");
    assert_eq!(amd_gpu_present(&nokfd, &root), Some(false));
    assert_eq!(amd_gpu_present(&root, &root), Some(true));
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_missing_library_is_no_gpu_without_an_amd_gpu() {
    let names = vec!["libdiescope-absent.so.27".to_string()];
    assert!(open_lib(&names, None).unwrap().is_none());
}

#[test]
fn an_init_error_is_named_and_no_driver_means_no_gpu() {
    let e = start(|f| {
        f.version = (26, [2, 2, 0]);
        f.init_status = 7;
    })
    .err()
    .unwrap();
    assert_eq!(
        e.to_string(),
        "amdsmi_init failed: fake failure (amd-smi status 7)"
    );
    let none = start(|f| {
        f.version = (26, [2, 2, 0]);
        f.init_status = DRIVER_NOT_LOADED;
    });
    assert!(none.unwrap().is_none());
}

#[test]
fn a_failed_bdf_read_fails_discovery_and_shuts_amd_smi_down() {
    let e = start(|f| {
        f.version = (26, [2, 2, 0]);
        f.bdfs = vec![0x100, 0x200, 0x300];
        f.bdf_fails_at = Some(2);
    })
    .err()
    .unwrap();
    assert_eq!(
        e.to_string(),
        "amdsmi_get_gpu_device_bdf failed: fake failure (amd-smi status 1)"
    );
    assert_eq!(fake(|f| f.shutdowns), 1);
}

#[test]
fn a_run_where_amd_smi_never_gives_gfx_activity_has_an_error_naming_it() {
    let mut dev = device(vec![None; 50]);
    assert_eq!(dev.util_error(), None, "nothing polled yet");
    let mut spans = Vec::new();
    for i in 0..50 {
        dev.read_util(S + i * S / 20, &mut spans);
    }
    assert!(spans.is_empty());
    let why = dev.util_error().unwrap();
    assert!(
        why.contains("gfx_activity") && why.contains("50 polls"),
        "{why}"
    );
}

#[test]
fn a_single_reading_that_books_no_span_is_still_no_gpu_util() {
    let mut dev = device(vec![Some(40.0), None, None]);
    let mut spans = Vec::new();
    for t in [S, S + S / 20, S + S / 10] {
        dev.read_util(t, &mut spans);
    }
    assert!(spans.is_empty());
    assert!(dev.util_error().unwrap().contains("gfx_activity"));
}

#[test]
fn one_usable_gfx_activity_reading_is_enough() {
    let mut dev = device(vec![None, Some(40.0), None]);
    let mut spans = Vec::new();
    for i in 0..3 {
        dev.read_util(S + i * S / 20, &mut spans);
    }
    assert_eq!(dev.util_error(), None);
}

#[test]
fn a_library_missing_a_function_is_refused_by_name() {
    fake(|f| f.version = (27, [2, 0, 0]));
    let only_version = |name: &[u8]| -> Result<*mut c_void> {
        match name {
            b"amdsmi_get_lib_version" => Ok(f_version as *mut c_void),
            _ => bail!("{} is missing", String::from_utf8_lossy(name)),
        }
    };
    let e = Smi::load(&only_version).err().unwrap().to_string();
    assert_eq!(e, "amdsmi_init is missing");
}

#[test]
fn a_failed_socket_listing_is_named_and_no_processor_is_asked_for() {
    let e = start(|f| {
        f.version = (26, [2, 2, 0]);
        f.bdfs = vec![1];
        f.sockets_status = 3;
    })
    .err()
    .unwrap();
    assert_eq!(
        e.to_string(),
        "amdsmi_get_socket_handles failed: fake failure (amd-smi status 3)"
    );
    assert_eq!(
        fake(|f| (f.processor_calls, f.bdf_calls, f.shutdowns)),
        (0, 0, 1)
    );
}

#[test]
fn a_failed_processor_listing_is_named_and_no_bdf_is_read() {
    let e = start(|f| {
        f.version = (26, [2, 2, 0]);
        f.bdfs = vec![1];
        f.processors_status = 4;
    })
    .err()
    .unwrap();
    assert_eq!(
        e.to_string(),
        "amdsmi_get_processor_handles failed: fake failure (amd-smi status 4)"
    );
    assert_eq!(fake(|f| (f.bdf_calls, f.shutdowns)), (0, 1));
}

#[test]
fn failed_asic_driver_and_activity_reads_leave_the_reading_out() {
    let smi = start(|f| {
        f.version = (26, [2, 2, 0]);
        f.bdfs = vec![0x100];
        f.asic_status = Some(5);
        f.driver_status = Some(6);
        f.activity_status = Some(7);
    })
    .unwrap()
    .unwrap();
    let (h, bdf) = (smi.gpus[0].1, smi.gpus[0].0);
    let (ident, device_id) = smi.identity(0, bdf, h);
    assert_eq!(device_id, None);
    assert_eq!(ident.name, "");
    assert_eq!((ident.driver, ident.architecture), (None, None));
    assert_eq!(smi.compute_units(h), None);
    assert_eq!(smi.gfx_activity(h), None);
}

#[test]
fn libraries_outside_the_recorded_runs_get_one_note() {
    let recorded = device(vec![]).with_library("rocprofiler_sdk", "1.1.0".into());
    assert!(recorded.util_notes().is_empty());
    let newer = device_on(vec![], "27.2.0").with_library("rocprofiler_sdk", "1.4.2".into());
    assert_eq!(
        newer.util_notes(),
        [
            "library versions outside the recorded runs: amd_smi 27.2.0 (recorded: 26.2), \
          rocprofiler_sdk 1.4.2 (recorded: 1.1.0)"
        ]
    );
}

#[test]
fn the_hbm_note_names_the_running_version_when_the_layout_is_unrecorded() {
    use crate::collect::amd::{smi::HbmSource, units::hbm_note};
    assert_eq!(
        hbm_note(HbmSource::UmcUntested, "27.2.0"),
        "HBM source: amd-smi umc_activity; this amd-smi is 27.2.0 and its metrics layout \
         is recorded on 26.2 only"
    );
    assert_eq!(
        hbm_note(HbmSource::Accumulator, "26.2.2"),
        "HBM source: amd-smi mem_activity_acc"
    );
}
