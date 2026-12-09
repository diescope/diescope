//! The child's end of the sampler: `diescope sampler`, which serves one chip source to
//! its parent until it quits or goes.

use super::proto::{self, Request, Response};
use super::{Cadence, Served};
use crate::collect::{ChipSource, Sample};
use crate::env;
use anyhow::{bail, Context as _, Result};
use std::io::{BufRead, Write};
#[cfg(target_os = "linux")]
use std::io::{BufReader, BufWriter};
#[cfg(target_os = "linux")]
use std::process::ExitCode;
use std::time::Duration;

/// `DIESCOPE_SAMPLER_ARGS`, appended to the child's arguments: how tests put the fake
/// source behind `run`. The child refuses the fake outside tests.
pub(crate) fn test_args() -> Vec<String> {
    std::env::var(env::SAMPLER_ARGS)
        .map(|v| v.split_whitespace().map(String::from).collect())
        .unwrap_or_default()
}

/// The child's arguments.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Args {
    pub(crate) bus_id: String,
    pub(crate) arch: Option<String>,
    pub(crate) cadence: Option<Cadence>,
    pub(crate) values: usize,
    /// The GPU's peak memory bandwidth, bytes per second, when the parent knows it.
    pub(crate) memory_peak: Option<f64>,
    /// Sample the table's calibrate counts too (`UnitTable::calibrate_counts`).
    pub(crate) calibrate_counts: bool,
    /// The CUs the AMD counters are normalized by, when the parent knows them.
    pub(crate) cus: Option<u32>,
    /// A synthetic source for tests: samples per drain (0 for as many as the time since
    /// the last drain holds), and the drain that raises SIGFPE or hangs, if one does.
    pub(crate) fake: Option<usize>,
    pub(crate) crash_after: Option<u64>,
    pub(crate) hang_after: Option<u64>,
    /// The fake prints to stdout, which must not reach the protocol.
    pub(crate) noise: bool,
    /// The fake says its interval varies, as a clock-count trigger does.
    pub(crate) fake_interval_varies: bool,
    /// The fake gives every value this, where it would count up.
    pub(crate) fake_value: Option<f64>,
}

impl Args {
    /// The arguments for a child sampling `bus_id`.
    pub(crate) fn for_device(
        bus_id: &str,
        arch: Option<&str>,
        cadence: Cadence,
        values: usize,
        memory_peak: Option<f64>,
    ) -> Vec<String> {
        let mut a = vec![
            "--bus-id".into(),
            bus_id.into(),
            "--interval-ms".into(),
            cadence.interval_ms.to_string(),
            "--drain-ms".into(),
            cadence.drain_ms.to_string(),
            "--hold-ms".into(),
            cadence.hold_ms.to_string(),
            "--values".into(),
            values.to_string(),
        ];
        if let Some(arch) = arch {
            a.extend(["--arch".into(), arch.into()]);
        }
        if let Some(peak) = memory_peak {
            a.extend(["--memory-peak".into(), peak.to_string()]);
        }
        a
    }

    pub(crate) fn parse(mut args: impl Iterator<Item = String>) -> Result<Self> {
        let mut a = Args::default();
        let mut c = Cadence {
            interval_ms: 0,
            drain_ms: 0,
            hold_ms: 0,
        };
        let mut have_cadence = false;
        while let Some(k) = args.next() {
            let mut v = || args.next().with_context(|| format!("{k} needs a value"));
            let mut num = || -> Result<u64> {
                let s = v()?;
                s.parse().with_context(|| format!("{k} {s}"))
            };
            match k.as_str() {
                "--bus-id" => a.bus_id = v()?,
                "--arch" => a.arch = Some(v()?),
                "--interval-ms" => (c.interval_ms, have_cadence) = (num()?, true),
                "--drain-ms" => c.drain_ms = num()?,
                "--hold-ms" => c.hold_ms = num()?,
                "--values" => a.values = num()? as usize,
                "--memory-peak" => {
                    let s = v()?;
                    a.memory_peak = Some(s.parse().with_context(|| format!("{k} {s}"))?);
                }
                "--calibrate-counts" => a.calibrate_counts = true,
                "--cus" => a.cus = Some(u32::try_from(num()?).context("--cus")?),
                "--fake" => a.fake = Some(num()? as usize),
                "--fake-crash-after" => a.crash_after = Some(num()?),
                "--fake-hang-after" => a.hang_after = Some(num()?),
                "--fake-noise" => a.noise = true,
                "--fake-interval-varies" => a.fake_interval_varies = true,
                "--fake-value" => {
                    let s = v()?;
                    a.fake_value = Some(s.parse().with_context(|| format!("{k} {s}"))?);
                }
                "--help" | "-h" => {
                    bail!("The sampler is internal. Diescope starts it. See diescope --help.")
                }
                other => bail!("unknown sampler option '{other}'"),
            }
        }
        a.cadence = have_cadence.then_some(c);
        Ok(a)
    }
}

/// A synthetic source for tests. Samples are 10 ms apart, with values counting up (or all
/// one value), `per_drain` a drain, or as many as the time since the last drain holds.
/// Each drain reports one sample that lost its timing, so timing notes cross too.
pub(crate) struct FakeChip {
    pub(super) chip: String,
    per_drain: Option<usize>,
    values: usize,
    t: u64,
    drains: u64,
    untimed: u64,
    pub(super) crash_after: Option<u64>,
    pub(super) hang_after: Option<u64>,
    /// From this drain on, samples carry one value fewer than the hello says.
    pub(super) short_after: Option<u64>,
    /// Samples each drain reports dropped for a reason of its own that marks the run,
    /// and those not yet reported.
    pub(super) noted_per_drain: u64,
    noted: u64,
    /// What crashing does: SIGFPE in the child; in tests, a panic that ends the thread.
    pub(super) crash: fn(),
    /// What `interval_varies` answers.
    pub(super) interval_varies: bool,
    /// Every value, where there is one.
    pub(super) value: Option<f64>,
}

/// How far apart the fake's samples are.
const FAKE_STEP_NS: u64 = 10_000_000;

impl FakeChip {
    pub(super) fn new(per_drain: Option<usize>, values: usize, t: u64) -> Self {
        FakeChip {
            chip: "FAKE".into(),
            per_drain,
            values,
            t,
            drains: 0,
            untimed: 0,
            crash_after: None,
            hang_after: None,
            short_after: None,
            noted_per_drain: 0,
            noted: 0,
            crash: raise_sigfpe,
            interval_varies: false,
            value: None,
        }
    }
}

fn raise_sigfpe() {
    // A test's crash, not a real one: not dumpable, so it leaves no core to mistake
    // for the decoder's.
    // SAFETY: prctl is variadic; PR_SET_DUMPABLE reads one unsigned long, 0 or 1, and no
    // pointers.
    #[cfg(target_os = "linux")]
    unsafe {
        libc::prctl(libc::PR_SET_DUMPABLE, 0 as std::ffi::c_ulong)
    };
    // SAFETY: raise has no preconditions; it delivers SIGFPE to this process, which is
    // the point.
    unsafe { libc::raise(libc::SIGFPE) };
}

impl ChipSource for FakeChip {
    fn label(&self) -> &'static str {
        "fake"
    }

    fn chip(&self) -> &str {
        &self.chip
    }

    fn interval_varies(&self) -> bool {
        self.interval_varies
    }

    /// Turning it off hands back what's left, as the real source does.
    fn set(&mut self, on: bool, _disable: bool, out: &mut Vec<Sample>) -> Result<()> {
        if on {
            Ok(())
        } else {
            self.drain(out)
        }
    }

    fn drain(&mut self, out: &mut Vec<Sample>) -> Result<()> {
        self.drains += 1;
        if self.crash_after.is_some_and(|k| self.drains > k) {
            (self.crash)();
        }
        if self.hang_after.is_some_and(|k| self.drains > k) {
            loop {
                std::thread::sleep(Duration::from_secs(3600));
            }
        }
        let n = if self.short_after.is_some_and(|k| self.drains > k) {
            self.values.saturating_sub(1)
        } else {
            self.values
        };
        let now = crate::time::now_ns();
        let mut made = 0;
        while match self.per_drain {
            Some(per_drain) => made < per_drain,
            None => self.t + FAKE_STEP_NS <= now,
        } {
            let start = self.t;
            self.t += FAKE_STEP_NS;
            made += 1;
            out.push(Sample {
                start_ns: start,
                end_ns: self.t,
                values: (0..n)
                    .map(|i| self.value.unwrap_or((self.drains * 100 + i as u64) as f64))
                    .collect(),
            });
        }
        self.untimed += 1;
        self.noted += self.noted_per_drain;
        Ok(())
    }
}

impl Served for FakeChip {
    fn values(&self) -> usize {
        self.values
    }
    fn room(&self) -> Option<u32> {
        Some(64)
    }
    fn static_notes(&self) -> Vec<String> {
        vec!["fake source".into()]
    }
    fn take_timing(&mut self) -> (u64, u64) {
        (0, std::mem::take(&mut self.untimed))
    }
    fn take_noted(&mut self) -> Vec<(String, u64, bool)> {
        let n = std::mem::take(&mut self.noted);
        let why = (n > 0).then(|| ("dropped by the fake".to_string(), n, true));
        why.into_iter().collect()
    }
}

/// Readies this process to be the child: it dies with its parent, writes to the
/// terminal can't stop it, and stdout goes to stderr, so a library that prints can't
/// corrupt the protocol, which keeps the original stdout on a descriptor that closes on
/// exec. Returns the protocol's writer.
#[cfg(target_os = "linux")]
fn become_child() -> Result<std::fs::File> {
    use std::os::fd::FromRawFd as _;
    // The signal comes when the thread that spawned this process ends, not the parent
    // process: `run` spawns from its main thread, which lives as long.
    // SAFETY: prctl is variadic; PR_SET_PDEATHSIG reads one unsigned long, a signal
    // number, and no pointers.
    #[cfg(target_os = "linux")]
    unsafe {
        libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM as std::ffi::c_ulong)
    };
    // The child has its own process group, which the terminal treats as background:
    // with `stty tostop`, a write to it would stop the child with SIGTTOU. Blocked, the
    // write goes through. Threads CUDA and CUPTI start later inherit the mask.
    // SAFETY: an all-zero `sigset_t` is valid storage for `sigemptyset` to fill; the set
    // is valid for these calls, the old set isn't asked for, and this process has no
    // other threads yet.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&raw mut set);
        libc::sigaddset(&raw mut set, libc::SIGTTOU);
        libc::sigprocmask(libc::SIG_BLOCK, &raw const set, std::ptr::null_mut());
    }
    // SAFETY: fd 1 is this process's stdout, open since start; F_DUPFD_CLOEXEC returns
    // a new descriptor for it, 3 or above, closed on exec, or -1.
    let proto_fd = unsafe { libc::fcntl(1, libc::F_DUPFD_CLOEXEC, 3) };
    if proto_fd < 0 {
        bail!(
            "could not duplicate stdout: {}",
            std::io::Error::last_os_error()
        );
    }
    // SAFETY: fds 2 and 1 are open; dup2 makes 1 refer to stderr's file.
    if unsafe { libc::dup2(2, 1) } < 0 {
        bail!(
            "could not point stdout at stderr: {}",
            std::io::Error::last_os_error()
        );
    }
    // SAFETY: `proto_fd` is a fresh descriptor from fcntl, owned by nothing else.
    Ok(unsafe { std::fs::File::from_raw_fd(proto_fd) })
}

/// Whether the environment lets the fake source run, so it can't stand in for counters
/// by accident.
#[cfg(target_os = "linux")]
fn fake_allowed() -> bool {
    matches!(
        std::env::var(env::TEST).as_deref(),
        Ok("1" | crate::collect::fake::HOOK_VALUE)
    )
}

/// `diescope sampler`: serves one chip source to the parent until it quits or goes.
#[cfg(target_os = "linux")]
pub(crate) fn serve(args: impl Iterator<Item = String>) -> Result<ExitCode> {
    let a = Args::parse(args)?;
    let out = become_child()?;
    let mut w = BufWriter::new(out);
    if a.noise {
        println!("noise from the sampler's stdout");
    }
    // From here a failure goes to the parent over the pipe, which says why.
    let source: Result<Box<dyn Served>> = match a.fake {
        Some(_) if !fake_allowed() => Err(anyhow::anyhow!(
            "the fake sampler is for tests; it needs {}=1",
            env::TEST
        )),
        Some(per_drain) => {
            // Wall clock, so a run's window holds the fake's samples.
            let mut f = FakeChip::new(
                (per_drain > 0).then_some(per_drain),
                a.values,
                crate::time::now_ns(),
            );
            f.crash_after = a.crash_after;
            f.hang_after = a.hang_after;
            f.interval_varies = a.fake_interval_varies;
            f.value = a.fake_value;
            Ok(Box::new(f))
        }
        None => {
            let cadence = a.cadence.context("the sampler needs --interval-ms")?;
            match a.arch.as_deref() {
                Some(arch) if arch.starts_with("gfx") => crate::collect::amd::open_sampler(
                    &a.bus_id,
                    arch,
                    cadence,
                    a.values,
                    a.calibrate_counts,
                    a.cus,
                ),
                _ => crate::collect::nvidia::open_sampler(
                    &a.bus_id,
                    a.arch.as_deref(),
                    cadence,
                    a.values,
                    a.memory_peak,
                    a.calibrate_counts,
                ),
            }
        }
    };
    match source {
        Ok(mut s) => {
            let stdin = BufReader::new(std::io::stdin().lock());
            serve_on(s.as_mut(), stdin, &mut w)?;
            Ok(ExitCode::SUCCESS)
        }
        Err(e) => {
            proto::write_response(&mut w, &Response::Err(format!("{e:#}")))?;
            Ok(ExitCode::from(1))
        }
    }
}

/// Says hello, then answers requests from `r` on `w` until a quit or the end of `r`.
pub(super) fn serve_on(
    source: &mut dyn Served,
    mut r: impl BufRead,
    w: &mut impl Write,
) -> Result<()> {
    proto::write_response(
        w,
        &Response::Hello {
            label: source.label().into(),
            chip: source.chip().into(),
            values: u32::try_from(source.values()).context("too many values")?,
            room: source.room().unwrap_or(0),
            notes: source.static_notes(),
            interval_varies: source.interval_varies(),
        },
    )?;
    while let Some(req) = proto::read_request(&mut r)? {
        let mut samples = Vec::new();
        let result = match req {
            Request::Set { on, disable } => source.set(on, disable, &mut samples),
            Request::Drain => source.drain(&mut samples),
            Request::Quit => break,
        };
        // Samples taken before a failure are kept, as in process.
        let s = samples
            .into_iter()
            .map(|s| (s.start_ns, s.end_ns, s.values))
            .collect();
        proto::write_samples(w, s)?;
        let (fills, untimed) = source.take_timing();
        let noted = source.take_noted();
        if fills > 0 || untimed > 0 || !noted.is_empty() {
            proto::write_response(
                w,
                &Response::Timing {
                    fills,
                    untimed,
                    noted,
                },
            )?;
        }
        let end = match result {
            Ok(()) => Response::Ok,
            Err(e) => Response::Err(format!("{e:#}")),
        };
        proto::write_response(w, &end)?;
    }
    w.flush()?;
    Ok(())
}
