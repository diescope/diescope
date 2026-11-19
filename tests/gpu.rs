//! Hardware tests: the real binary measuring known loads on a real GPU. Each load is a CUDA
//! program (`gpu/burn.cu`) with an answer worked out without the chip counters, from what it
//! executed over the cycles the SM's own counter says passed, so a test checks the counters
//! against something else.
//!
//! They need an otherwise idle NVIDIA GPU, nvcc (or a `burn` built elsewhere, named by
//! `DIESCOPE_BURN`), the driver, CUPTI and permission to read counters (`diescope setup`
//! says what's missing), and they hold the GPU for about a minute. They run only with
//! `DIESCOPE_GPU_TESTS=1`:
//!
//!     DIESCOPE_GPU_TESTS=1 cargo test --release --test gpu
//!
//! Without the module option that opens counters to every user, give the binary the
//! capability with `sudo setcap cap_sys_admin+ep target/release/diescope`, then run the test
//! program from `target/release/deps` directly. Cargo links the binary again each time it
//! runs, which removes the capability.
#![cfg(unix)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

/// The tests share one GPU, so they take turns.
static GPU: Mutex<()> = Mutex::new(());

/// The GPU, for as long as the guard lives, or `None` when hardware tests are off.
fn gpu() -> Option<MutexGuard<'static, ()>> {
    let on = std::env::var_os("DIESCOPE_GPU_TESTS").is_some_and(|v| !v.is_empty() && v != "0");
    if !on {
        eprintln!("DIESCOPE_GPU_TESTS is not set; skipping");
        return None;
    }
    // A test that failed holding the lock poisoned it. The GPU is free all the same.
    Some(GPU.lock().unwrap_or_else(PoisonError::into_inner))
}

fn nvcc() -> Option<PathBuf> {
    let mut candidates = vec![PathBuf::from("nvcc")];
    for root in [
        std::env::var("CUDA_HOME").ok(),
        Some("/usr/local/cuda".into()),
        Some("/opt/cuda".into()),
    ]
    .into_iter()
    .flatten()
    {
        candidates.push(Path::new(&root).join("bin/nvcc"));
    }
    candidates
        .into_iter()
        .find(|c| Command::new(c).arg("--version").output().is_ok())
}

/// The load program: `DIESCOPE_BURN` if set, else `gpu/burn.cu` built for the installed
/// GPU, once.
fn burn() -> &'static Path {
    static BURN: OnceLock<PathBuf> = OnceLock::new();
    BURN.get_or_init(|| {
        if let Some(prebuilt) = std::env::var_os("DIESCOPE_BURN") {
            return prebuilt.into();
        }
        let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join("burn");
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/gpu/burn.cu");
        let nvcc = nvcc().expect("nvcc not found: put it on PATH or set CUDA_HOME");
        let built = Command::new(nvcc)
            .args(["-O2", "-std=c++17", "-arch=native"])
            .arg(&source)
            .arg("-o")
            .arg(&out)
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "nvcc failed:\n{}",
            String::from_utf8_lossy(&built.stderr)
        );
        out
    })
}

/// What one `diescope run` of a load measured.
#[derive(Debug)]
struct Measured {
    gpu_util: f64,
    die_util: f64,
    /// The unit the report names as the limit.
    limiting: String,
    /// The program's own answers, by name.
    expect: HashMap<String, f64>,
    /// Each unit's mean over the samples where the chip was busy (DIE-Util over 10%), by
    /// its samples.csv column. Empty when the chip never was.
    busy: HashMap<String, f64>,
}

impl Measured {
    fn expect(&self, key: &str) -> f64 {
        *self
            .expect
            .get(key)
            .unwrap_or_else(|| panic!("the program gave no {key}: {self:?}"))
    }

    fn busy(&self, column: &str) -> f64 {
        *self
            .busy
            .get(column)
            .unwrap_or_else(|| panic!("no {column} over the busy samples: {self:?}"))
    }
}

/// The mean of each column over the rows where `die_util_pct` is over 10. Values that
/// aren't numbers are left out.
fn busy_means(csv: &str) -> HashMap<String, f64> {
    let mut lines = csv.lines();
    let header: Vec<&str> = lines
        .next()
        .expect("samples.csv has a header")
        .split(',')
        .collect();
    let die = header.iter().position(|c| *c == "die_util_pct").unwrap();
    let mut sums: HashMap<&str, (f64, u32)> = HashMap::new();
    for row in lines {
        let cells: Vec<&str> = row.split(',').collect();
        let busy = cells[die].parse::<f64>().is_ok_and(|v| v > 10.0);
        for (name, cell) in header.iter().zip(&cells) {
            if let (true, Ok(v)) = (busy, cell.parse::<f64>()) {
                if v.is_finite() {
                    let e = sums.entry(*name).or_default();
                    *e = (e.0 + v, e.1 + 1);
                }
            }
        }
    }
    sums.into_iter()
        .map(|(k, (sum, n))| (k.to_string(), sum / f64::from(n)))
        .collect()
}

/// Runs `diescope run` on GPU `measured` with `mode` running on GPU `loaded`, for
/// `seconds`.
fn measure_across(mode: &str, seconds: u32, measured: u32, loaded: u32) -> Measured {
    let dir =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("gpu-{mode}-{measured}-{loaded}"));
    let _ = std::fs::remove_dir_all(&dir);
    let out = Command::new(env!("CARGO_BIN_EXE_diescope"))
        .args(["run", "--device", &measured.to_string(), "--report"])
        .arg(&dir)
        .arg("--")
        .arg(burn())
        .args([mode, &seconds.to_string(), &loaded.to_string()])
        .env_remove("DIESCOPE_TEST")
        // So CUDA numbers the GPUs as nvidia-smi does, and `loaded` means the same GPU.
        .env("CUDA_DEVICE_ORDER", "PCI_BUS_ID")
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{err}");
    let expect = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut words = l.strip_prefix("expect ")?.split_whitespace();
            Some((words.next()?.to_string(), words.next()?.parse().ok()?))
        })
        .collect();
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("report.json")).unwrap()).unwrap();
    let number = |key: &str| report["results"][key].as_f64().unwrap();
    Measured {
        gpu_util: number("gpu_util_pct"),
        die_util: number("die_util_pct"),
        limiting: report["results"]["limiting_unit"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        expect,
        busy: busy_means(&std::fs::read_to_string(dir.join("samples.csv")).unwrap()),
    }
}

fn measure(mode: &str, seconds: u32) -> Measured {
    measure_across(mode, seconds, 0, 0)
}

/// FP32 reads what the SMs' own cycle counter and the program's instruction count say, to
/// a few points. The loop's own instructions are about 2% of the issue slots.
#[test]
fn fp32_matches_the_fmas_the_program_issued() {
    let Some(_gpu) = gpu() else { return };
    let m = measure("fma", 4);
    let issued = m.expect("fp32_pct");
    assert!(
        (m.busy("fp32_pct") - issued).abs() <= 3.0,
        "{issued}: {m:?}"
    );
    assert!(
        m.busy("tensor_pct") < 2.0 && m.busy("dram_pct") < 2.0,
        "{m:?}"
    );
    assert_eq!(m.limiting, "FP32", "{m:?}");
}

/// Integer logic reads the ALU instructions issued, plus the loop's own, which run on the
/// same pipe.
#[test]
fn int_logic_matches_the_alu_instructions_the_program_issued() {
    let Some(_gpu) = gpu() else { return };
    let m = measure("int", 4);
    let issued = m.expect("int_logic_pct");
    let read = m.busy("int_logic_pct");
    assert!(
        (issued - 1.0..=issued + 3.0).contains(&read),
        "{issued}: {m:?}"
    );
    assert!(m.busy("fp32_pct") < 5.0, "{m:?}");
    assert_eq!(m.limiting, "Int/logic", "{m:?}");
}

/// Matrix multiplies from registers keep the tensor pipe busy and nothing else.
#[test]
fn tensor_reads_busy_under_matrix_multiplies() {
    let Some(_gpu) = gpu() else { return };
    let m = measure("wmma", 4);
    assert!(m.busy("tensor_pct") >= 90.0, "{m:?}");
    assert!(
        m.busy("fp32_pct") < 2.0 && m.busy("dram_pct") < 2.0,
        "{m:?}"
    );
    // Turing's tensor unit shares a pipe with FP16 and is named for both.
    assert!(m.limiting.starts_with("Tensor"), "{m:?}");
}

#[test]
fn load_store_reads_busy_under_shared_memory_loads() {
    let Some(_gpu) = gpu() else { return };
    let m = measure("lds", 4);
    assert!(m.busy("load_store_pct") >= 90.0, "{m:?}");
    assert!(m.busy("dram_pct") < 2.0, "{m:?}");
    assert_eq!(m.limiting, "Load/store", "{m:?}");
}

/// 128-bit shared-memory loads fill the L1 data path while the load/store pipe that issues
/// them has room left, so L1 reads the bytes the program moved and limits the chip.
#[test]
fn l1_reads_the_bytes_wide_shared_memory_loads_move() {
    let Some(_gpu) = gpu() else { return };
    let m = measure("lds128", 4);
    let moved = m.expect("l1_pct");
    assert!((m.busy("l1_pct") - moved).abs() <= 3.0, "{moved}: {m:?}");
    assert!(m.busy("load_store_pct") < 60.0, "{m:?}");
    assert_eq!(m.limiting, "L1", "{m:?}");
}

/// A copy of buffers far larger than L2 is DRAM traffic. Where the chip reports bytes, they
/// match the bytes the program moved, within the margin ECC takes on a GPU that has it.
#[test]
fn dram_follows_a_copy_of_big_buffers() {
    let Some(_gpu) = gpu() else { return };
    let m = measure("copy", 4);
    assert!(m.busy("dram_pct") >= 50.0, "{m:?}");
    assert!(
        m.busy("tensor_pct") < 2.0 && m.busy("fp32_pct") < 2.0,
        "{m:?}"
    );
    assert_eq!(m.limiting, "DRAM", "{m:?}");
    if let Some(bytes_per_s) = m.busy.get("dram_bytes_per_s") {
        let ratio = bytes_per_s / 1e9 / m.expect("dram_gbps");
        assert!((0.9..=1.2).contains(&ratio), "{ratio}: {m:?}");
    }
}

/// Reads from a buffer that fits in L2 are L2 traffic, and the DRAM stays idle.
#[test]
fn l2_reads_do_not_reach_dram() {
    let Some(_gpu) = gpu() else { return };
    let m = measure("l2", 4);
    assert!(m.busy("l2_pct") >= 50.0, "{m:?}");
    assert!(m.busy("dram_pct") < 2.0, "{m:?}");
    assert_eq!(m.limiting, "L2", "{m:?}");
}

/// The case Diescope is for: one warp keeps nvidia-smi reading busy while the chip does
/// almost nothing.
#[test]
fn a_spinning_warp_reads_busy_to_nvidia_smi_and_idle_to_the_chip() {
    let Some(_gpu) = gpu() else { return };
    let m = measure("tiny", 4);
    assert!(m.gpu_util >= 70.0, "{m:?}");
    assert!(m.die_util < 5.0, "{m:?}");
}

#[test]
fn an_idle_gpu_reads_idle_to_both() {
    let Some(_gpu) = gpu() else { return };
    let m = measure("idle", 3);
    assert!(m.gpu_util < 3.0 && m.die_util < 1.0, "{m:?}");
}

/// A load busy half of the time reads about half to both, because both are time-weighted
/// over the run, and the chip is as busy as the kernel says while it runs.
#[test]
fn a_load_busy_half_the_time_reads_half_to_both() {
    let Some(_gpu) = gpu() else { return };
    let m = measure("duty", 6);
    assert!((35.0..=65.0).contains(&m.gpu_util), "{m:?}");
    assert!((0.8..=1.05).contains(&(m.die_util / m.gpu_util)), "{m:?}");
}

fn gpu_count() -> u32 {
    let out = Command::new(env!("CARGO_BIN_EXE_diescope"))
        .arg("setup")
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find_map(|l| {
            l.split("GPUs detected through NVML:")
                .nth(1)?
                .trim()
                .parse()
                .ok()
        })
        .unwrap_or(0)
}

/// A load on one GPU doesn't show on another.
#[test]
fn a_load_on_another_gpu_is_not_measured() {
    let Some(_gpu) = gpu() else { return };
    if gpu_count() < 2 {
        eprintln!("one GPU here; skipping");
        return;
    }
    let other = measure_across("fma", 4, 0, 1);
    assert!(other.gpu_util < 3.0 && other.die_util < 1.0, "{other:?}");
    let same = measure_across("fma", 4, 1, 1);
    assert!(same.die_util > 50.0, "{same:?}");
}

/// The rows of a report's CSV `name` as numbers, a cell that isn't one as NaN.
fn csv_rows(dir: &Path, name: &str) -> Vec<Vec<f64>> {
    std::fs::read_to_string(dir.join(name))
        .unwrap()
        .lines()
        .skip(1)
        .map(|l| {
            l.split(',')
                .map(|c| c.parse().unwrap_or(f64::NAN))
                .collect()
        })
        .collect()
}

/// gpu_util.csv's spans follow the load, and over samples.csv's times, gaps at each drain
/// included, they give report.json's GPU-Util.
#[test]
fn gpu_util_csv_follows_a_load_that_starts_and_stops() {
    let Some(_gpu) = gpu() else { return };
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("gpu-util-csv");
    let _ = std::fs::remove_dir_all(&dir);
    // sleep, not burn's idle mode, so no CUDA context opens or closes at either end. A GPU
    // that samples GPU-Util once a second still reads busy for 3 s of the 4.
    let out = Command::new(env!("CARGO_BIN_EXE_diescope"))
        .args(["run", "--report"])
        .arg(&dir)
        .args(["--", "sh", "-c", r#"sleep 2 && "$0" fma 4 && sleep 2"#])
        .arg(burn())
        .env_remove("DIESCOPE_TEST")
        .env("CUDA_DEVICE_ORDER", "PCI_BUS_ID")
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let util = csv_rows(&dir, "gpu_util.csv");
    let (first, last) = (util[0][2], util.last().unwrap()[2]);
    assert!(first < 5.0 && last < 5.0, "{util:?}");
    let busy_s = util
        .chunk_by(|a, b| (a[2] > 90.0) == (b[2] > 90.0))
        .filter(|run| run[0][2] > 90.0)
        .map(|run| run[run.len() - 1][1] - run[0][0])
        .fold(0.0, f64::max);
    assert!(busy_s >= 2.0, "busy for {busy_s} s: {util:?}");

    let (mut sum, mut covered) = (0.0, 0.0);
    for chip in csv_rows(&dir, "samples.csv") {
        for span in &util {
            let overlap = span[1].min(chip[1]) - span[0].max(chip[0]);
            if overlap > 0.0 {
                sum += span[2] * overlap;
                covered += overlap;
            }
        }
    }
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("report.json")).unwrap()).unwrap();
    let (got, want) = (
        sum / covered,
        report["results"]["gpu_util_pct"].as_f64().unwrap(),
    );
    assert!(
        (got - want).abs() < 1e-6,
        "{got} from the CSVs, {want} in the report"
    );
}
