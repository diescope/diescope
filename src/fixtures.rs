//! Recorded runs for tests: chip samples and GPU-Util spans from a real NVIDIA GPU, in the
//! files `testdata/` holds. Tests that need numbers read them from here, so what they
//! assert comes from hardware and not from a model of it.

use crate::collect::apple::units::{self, Analysis, Powered};
use crate::collect::apple::xctrace_parse::{Bin, Counter, Kind};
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

/// A value of a recording's front matter: the text after `key: ` on its first line,
/// without quotes.
pub(crate) fn front_value<'a>(front: &'a str, key: &str) -> &'a str {
    let prefix = format!("{key}: ");
    let line = front
        .lines()
        .find_map(|l| l.trim_start().strip_prefix(&prefix))
        .unwrap_or_else(|| panic!("no {key} in the front matter"));
    line.trim_matches('"')
}

/// A Mac capture folder as `run --counters xctrace --report` wrote it on an M4 Max: the
/// report, the counter table of every 100 ms bin, GPU-Util, the kept bins' values, the
/// diagnostics and the load's stdout, copied unchanged.
pub(crate) struct MacCapture {
    pub(crate) report: serde_json::Value,
    diagnostics: serde_json::Value,
    pub(crate) counters_csv: &'static str,
    pub(crate) samples_csv: &'static str,
    pub(crate) stdout: &'static str,
}

fn parse(text: &str) -> serde_json::Value {
    serde_json::from_str(text).unwrap()
}

/// The known FMA load at full duty, 20 s, a 10 s capture from the run's start.
pub(crate) fn m4max_full() -> MacCapture {
    MacCapture {
        report: parse(include_str!("testdata/m4max_full/report.json")),
        diagnostics: parse(include_str!("testdata/m4max_full/diagnostics.json")),
        counters_csv: include_str!("testdata/m4max_full/counters.csv"),
        samples_csv: include_str!("testdata/m4max_full/samples.csv"),
        stdout: include_str!("testdata/m4max_full/stdout.txt"),
    }
}

/// llama-bench token generation on a 7B Q4_K_M model, a 10 s capture from 5 s in.
pub(crate) fn m4max_generate() -> MacCapture {
    MacCapture {
        report: parse(include_str!("testdata/m4max_generate/report.json")),
        diagnostics: parse(include_str!("testdata/m4max_generate/diagnostics.json")),
        counters_csv: include_str!("testdata/m4max_generate/counters.csv"),
        samples_csv: include_str!("testdata/m4max_generate/samples.csv"),
        stdout: include_str!("testdata/m4max_generate/stdout.txt"),
    }
}

/// A 1 GiB copy load, a capture from the run's start.
pub(crate) fn m4max_copy() -> MacCapture {
    MacCapture {
        report: parse(include_str!("testdata/m4max_copy/report.json")),
        diagnostics: parse(include_str!("testdata/m4max_copy/diagnostics.json")),
        counters_csv: include_str!("testdata/m4max_copy/counters.csv"),
        samples_csv: include_str!("testdata/m4max_copy/samples.csv"),
        stdout: include_str!("testdata/m4max_copy/stdout.txt"),
    }
}

/// The M1 Ultra's `run --counters xctrace --capture-s 5` over a short Metal
/// load, with the run's stdout, which was empty.
pub(crate) fn m1ultra_full() -> MacCapture {
    MacCapture {
        report: parse(include_str!("testdata/m1ultra_full/report.json")),
        diagnostics: parse(include_str!("testdata/m1ultra_full/diagnostics.json")),
        counters_csv: include_str!("testdata/m1ultra_full/counters.csv"),
        samples_csv: include_str!("testdata/m1ultra_full/samples.csv"),
        stdout: include_str!("testdata/m1ultra_full/stdout.txt"),
    }
}

const BIN_NS: u64 = 100_000_000;

fn field(line: &str, at: usize) -> &str {
    line.split(',').nth(at).unwrap()
}

impl MacCapture {
    fn window(&self, end: usize) -> u64 {
        self.diagnostics["bins"]["window"][end].as_u64().unwrap()
    }

    fn trace_start(&self) -> u64 {
        self.diagnostics["capture"]["trace_start_unix_ns"]
            .as_u64()
            .unwrap()
    }

    /// The run's end: the capture's window closes with the run, unless the report names
    /// its start, and then the run's own elapsed time.
    pub(crate) fn t_end(&self) -> u64 {
        match self.report["t_start_unix_ns"].as_u64() {
            Some(start) => start + self.elapsed_ns(),
            None => self.window(1),
        }
    }

    fn elapsed_ns(&self) -> u64 {
        (self.report["elapsed_s"].as_f64().unwrap() * 1e9).round() as u64
    }

    /// The run's start, exact: the report's elapsed time picks the line of the 100 ms
    /// grid, from the trace's start, that counters.csv's first bin lies on.
    pub(crate) fn t_start(&self) -> u64 {
        if let Some(start) = self.report["t_start_unix_ns"].as_u64() {
            return start;
        }
        let elapsed = self.elapsed_ns();
        let first = field(self.counters_csv.lines().nth(1).unwrap(), 0);
        let rel = (first.parse::<f64>().unwrap() * 1e9).round() as i128;
        let near = (self.t_end() - elapsed) as i128;
        let from = (near + rel - self.trace_start() as i128) as f64 / BIN_NS as f64;
        let grid = self.trace_start() as i128 + from.round() as i128 * BIN_NS as i128;
        (grid - rel) as u64
    }

    fn at(&self, secs: &str) -> u64 {
        (self.t_start() as i128 + (secs.parse::<f64>().unwrap() * 1e9).round() as i128) as u64
    }

    fn counters(&self) -> Vec<Counter> {
        let list = self.diagnostics["counters"]["list"].as_array().unwrap();
        list.iter()
            .map(|c| Counter {
                id: c["id"].as_u64().unwrap() as u32,
                name: c["name"].as_str().unwrap().into(),
                kind: match c["kind"].as_str().unwrap() {
                    "Percentage" => Kind::Percentage,
                    "Value" => Kind::Value,
                    _ => Kind::Other,
                },
                rings: c["rings"].as_u64().unwrap() as u32,
                weighted: c["weighted"].as_bool().unwrap(),
            })
            .collect()
    }

    /// Every counter's mean in every bin that had samples, at its offset from the
    /// trace's start, as the trace store gave them.
    fn bins(&self) -> Vec<Bin> {
        let rel = |line: &str| (field(line, 0).parse::<f64>().unwrap() * 1e9).round() as i128;
        let from = self.t_start() as i128 - self.trace_start() as i128;
        self.counters_csv
            .lines()
            .skip(1)
            .filter(|l| field(l, 4) != "0")
            .map(|l| Bin {
                start_ns: (from + rel(l)) as u64,
                counter: field(l, 2).parse().unwrap(),
                mean: field(l, 6).parse().unwrap(),
                samples: field(l, 4).parse().unwrap(),
                incomplete: field(l, 5).parse().unwrap(),
                rows: field(l, 9).parse().unwrap(),
            })
            .collect()
    }

    /// IOReport's powered fraction over each kept bin, from samples.csv's
    /// `gpu_powered_pct`, which no counter table holds.
    fn powered(&self) -> Vec<Powered> {
        let head = self.samples_csv.lines().next().unwrap();
        let at = head
            .split(',')
            .position(|h| h == "gpu_powered_pct")
            .unwrap();
        self.samples_csv
            .lines()
            .skip(1)
            .map(|l| Powered {
                start_ns: self.at(field(l, 0)),
                end_ns: self.at(field(l, 1)),
                fraction: field(l, at).parse::<f64>().unwrap() / 100.0,
            })
            .collect()
    }

    /// The layout and slots the production code gives the capture's counters on the
    /// M4 Max, and what its analyzer makes of the recorded bins over the capture's
    /// window, weighted by the powered fraction the report used.
    pub(crate) fn replay(&self) -> (Layout, Analysis) {
        self.analysis("Apple M4 Max", Some(40))
    }

    /// The same for `chip` with `cores`.
    pub(crate) fn analysis(&self, chip: &str, cores: Option<u32>) -> (Layout, Analysis) {
        let names: Vec<String> = self.counters().into_iter().map(|c| c.name).collect();
        let family = self.report["gpu"]["architecture"].as_str();
        let (layout, slots) = units::layout_for(&names, family, Some(chip), cores).unwrap();
        let found = units::analyze(
            &self.bins(),
            &self.counters(),
            &slots,
            layout.chip_units.len(),
            self.trace_start(),
            BIN_NS,
            &self.powered(),
            (self.window(0), self.window(1)),
        )
        .unwrap();
        (layout, found)
    }

    /// The bins the recorded run kept: start and end, and the value of each unit by its
    /// CSV column; NaN for a unit the recording's build had no column for.
    pub(crate) fn kept(&self, layout: &Layout) -> Vec<Sample> {
        let mut lines = self.samples_csv.lines();
        let head: Vec<&str> = lines.next().unwrap().split(',').collect();
        let column = |n: &str| {
            let key = format!("{}_pct", layout.key(n));
            head.iter().position(|h| *h == key)
        };
        let at: Vec<Option<usize>> = layout.units().map(column).collect();
        lines
            .map(|l| Sample {
                start_ns: self.at(field(l, 0)),
                end_ns: self.at(field(l, 1)),
                values: (at.iter())
                    .map(|i| i.map_or(f64::NAN, |i| field(l, i).parse().unwrap()))
                    .collect(),
            })
            .collect()
    }
}
