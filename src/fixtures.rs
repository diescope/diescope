//! Recorded runs for tests: chip samples and GPU-Util spans from a real NVIDIA GPU, in the
//! files `testdata/` holds. Tests that need numbers read them from here, so what they
//! assert comes from hardware and not from a model of it.

/// A folder of captured run files that the environment variable `var` names.
pub(crate) struct Capture(std::path::PathBuf);

impl Capture {
    /// None, after printing one line, when `var` is unset.
    pub(crate) fn open(var: &str) -> Option<Capture> {
        let Some(dir) = std::env::var_os(var) else {
            println!("skipped: {var} unset");
            return None;
        };
        Some(Capture(dir.into()))
    }

    /// The text of `name`; a missing file panics naming its path.
    pub(crate) fn read(&self, name: &str) -> String {
        let path = self.0.join(name);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }
}

impl Capture {
    /// The first `bytes` bytes of `name`, for files too big to read whole.
    pub(crate) fn read_prefix(&self, name: &str, bytes: u64) -> String {
        use std::io::Read as _;
        let path = self.0.join(name);
        let file = std::fs::File::open(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let mut buf = Vec::new();
        file.take(bytes).read_to_end(&mut buf).unwrap();
        String::from_utf8_lossy(&buf).into_owned()
    }
}

#[test]
#[should_panic(expected = "no-such-file.csv")]
fn a_configured_capture_without_the_file_fails_naming_it() {
    Capture(std::env::temp_dir()).read("no-such-file.csv");
}

use crate::collect::{Layout, Sample, UtilSource, UtilSpan};

/// Recorded on an RTX 5070 Ti Laptop GPU (GB205) with the counters drained every 1 s:
/// llama-bench `-ngl 99 -p 0 -n 128 -r 5` on Qwen2.5-7B-Instruct `Q4_K_M`. The run
/// printed GPU-Util 91.7%, DIE-Util 52.1% (Load/store), gap 39.6 percentage points.
pub(crate) const LLAMA_SAMPLES: &str = include_str!("testdata/llama_generate_m2_1s.csv");
pub(crate) const LLAMA_UTIL: &str = include_str!("testdata/llama_generate_m2_1s.gpu_util.csv");

/// The same machine: a 15 s 4K HEVC NVENC encode of ffmpeg's testsrc2, which printed
/// GPU-Util 8.4%, DIE-Util 93.8% (Video encode), gap -85.4 percentage points.
pub(crate) const NVENC_SAMPLES: &str = include_str!("testdata/nvenc_4k_hevc_m2_1s.csv");
pub(crate) const NVENC_UTIL: &str = include_str!("testdata/nvenc_4k_hevc_m2_1s.gpu_util.csv");

/// The layout the recordings were made with: Blackwell's, with its diagnostics and the
/// DRAM byte count, from before L1 was a unit.
pub(crate) fn layout() -> Layout {
    before_l1(crate::collect::nvidia::units::layout_for(Some("Blackwell")))
}

/// `layout` as it was before L1 was a unit, for samples recorded then: they hold no L1
/// value, and a sample missing a chip unit's value is dropped as broken.
pub(crate) fn before_l1(mut layout: Layout) -> Layout {
    let i = (layout.chip_units.iter())
        .position(|u| *u == "L1")
        .expect("the layout has L1");
    layout.chip_units.remove(i);
    layout.unit_slugs.remove(i);
    // The base layout says nothing about how units are read.
    if !layout.unit_info.is_empty() {
        layout.unit_info.remove(i);
    }
    layout
}

/// Chip samples in the recordings' CSV: a `#` line, a header, then start and end in Unix
/// ns and one value per column.
pub(crate) fn samples(csv: &str) -> Vec<Sample> {
    csv.lines()
        .filter(|l| !l.starts_with('#'))
        .skip(1)
        .map(|line| {
            let mut f = line.split(',');
            let mut int = || f.next().unwrap().parse::<u64>().unwrap();
            let (start_ns, end_ns) = (int(), int());
            let values = f.map(|v| v.parse::<f64>().unwrap()).collect();
            Sample {
                start_ns,
                end_ns,
                values,
            }
        })
        .collect()
}

/// GPU-Util spans in the recordings' CSV.
pub(crate) fn util(csv: &str) -> Vec<UtilSpan> {
    csv.lines()
        .skip(1)
        .map(|line| {
            let f: Vec<&str> = line.split(',').collect();
            UtilSpan {
                start_ns: f[0].parse().unwrap(),
                end_ns: f[1].parse().unwrap(),
                value: f[2].parse().unwrap(),
                source: match f[3] {
                    "nvml-samples" => UtilSource::Samples,
                    "nvml-polls" => UtilSource::Polls,
                    other => panic!("unknown source {other}"),
                },
            }
        })
        .collect()
}

/// The run window of a recording: the extent of its chip samples.
pub(crate) fn extent(samples: &[Sample]) -> (u64, u64) {
    let start = samples.iter().map(|s| s.start_ns).min().unwrap();
    let end = samples.iter().map(|s| s.end_ns).max().unwrap();
    (start, end)
}
