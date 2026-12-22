# Diescope

<div align="center">

[![Crate Badge]][Crate] [![License Badge]][License] [![CI Badge]][CI]\
[Website] · [Changelog] · [Contributing] · [Report a bug] · [Contact]

</div>

Diescope shows what a GPU's chip does while a program runs, on NVIDIA, AMD and Apple GPUs.

nvidia-smi's GPU-Util is the share of time in which at least one kernel was running. It
doesn't say how much of the chip that kernel used: one warp spinning on one SM reads close
to 100%. Diescope reads the chip's own performance counters and reports DIE-Util, how close
the busiest unit came to its peak throughput. It prints both for the same run, and the gap
between them.

## Example

`./gemm` multiplies 8192 by 8192 FP32 matrices with cuBLAS for 8 seconds on an RTX A5500.
Its own output is left out.

```
$ diescope run -- ./gemm fp32 8 0

diescope: './gemm fp32 8 0' ran 9.0 s on NVIDIA RTX A5500 (GA102)

  GPU-Util (nvidia-smi)        90.0%
  DIE-Util (diescope)          68.6%    limiting unit: FP32 (compute-limited)
    Compute                    68.6%
    Memory                     40.3%
  Engines                       0.0%    Video encode
  Utilization gap              21.4 percentage points

  Unit throughput, % of peak (time-weighted)
    Tensor            0.0%
    FP32             68.6%
    Int/logic         5.7%
    Load/store       33.1%
    L1               40.2%
    L2               23.0%
    DRAM             22.9%
    Video encode      0.0%
    Video decode      0.0%
  Diagnostics
    SM active        88.2%
    Occupancy        14.5%
    FMA heavy        65.8%
    FMA lite         71.4%
    DRAM throughput  22.9%

  Coverage: chip counters 98.9% of the run, GPU-Util 100.0% of that
  Sampler CPU: 2.68 s

  Note: 8 chip samples were dropped at drain boundaries, one per drain: the first sample after a counter drain reads unreliably.
```

nvidia-smi would call this GPU 90% busy. Its FP32 pipes ran at 69% of their peak, and they
were the limit. The tensor cores sat idle, because an FP32 GEMM doesn't use them.

## What the numbers mean

- **GPU-Util** is NVML's figure, the one nvidia-smi prints: the share of the run in which
  one or more kernels were running. On AMD it is amd-smi's figure, on Apple IOReport's.
- **DIE-Util** comes from the chip's counters: CUPTI PM sampling on NVIDIA and
  rocprofiler-sdk on AMD, every 10 ms, and an xctrace capture on Apple. For each sample, Diescope takes the busiest compute unit and the busiest
  memory unit, each as a percent of its peak, and keeps the larger. DIE-Util is the mean of
  those over the run, weighted by time.
- **Compute** and **Memory** are the same mean for each class alone. **Engines** is the
  busiest video engine, on NVIDIA. It counts toward neither.
- **Utilization gap** is GPU-Util minus DIE-Util, in percentage points.

NVIDIA's units:

| Unit | Class | What it measures |
|---|---|---|
| Tensor | compute | The Tensor Cores. On Turing the unit is Tensor+FP16, a pipe it shares with FP16 math. |
| FP32 | compute | The FP32 pipes. |
| Int/logic | compute | The pipe that runs most integer and logic instructions. |
| Load/store | compute | The pipe that issues loads and stores to global, local and shared memory. |
| L1 | memory | The SM's L1 data cache and shared memory: the data path loads and stores move through. On Turing the counter is doubled, since its L1 returns half the bytes a cycle the counter's peak assumes. |
| L2 | memory | L2 cache throughput. |
| DRAM | memory | Device memory bandwidth. With ECC on, it includes the ECC traffic. |
| Video encode, Video decode | engine | NVENC and NVDEC, as NVML reports them. |

A unit's percent is NVIDIA's percent of peak for its counter, the figure Nsight Compute
shows. The peak is at the clock the chip ran at, so a GPU held to a low clock can still
read 100%. Turing's DRAM is one exception: its percent counter doesn't fit in one pass with
the others, so Diescope divides the bytes moved by the bandwidth at the highest memory clock.
Turing's L1 is the other: its counter tops out at 50%, so Diescope doubles it.

The diagnostics, such as SM active and Occupancy, give context. They aren't part of
DIE-Util.

## Supported GPUs

NVIDIA GPUs on Linux with one of these chips:

| Architecture | Chips |
|---|---|
| Turing | TU102, TU104, TU106 |
| Ampere | GA100, GA102, GA103, GA104, GA106, GA107 |
| Ada | AD102, AD103, AD104, AD106, AD107 |
| Hopper | GH100 |
| Blackwell | GB202, GB203, GB205, GB206, GB207 |
| Blackwell GB100 | GB100, GB102, GB110, GB112 |

On any other NVIDIA chip, `diescope run` stops before it starts your command and names the chips
it supports.

The hardware tests have run on a Tesla T4 (TU104) and an RTX A5500 (GA102). The other
chips' unit tables are checked against CUPTI's own answers for each chip, which need no GPU
(`cupti/README.md`).

AMD GPUs on Linux: the MI300X, MI325X and MI355X, each in SPX mode. The MI355X is new:
Diescope has not yet completed a successful run on one. The units are Matrix and Vector
(compute), and L2, LDS and HBM (memory). Diescope refuses any other AMD GPU before it
starts your command.

Apple silicon Macs report GPU-Util. With `--counters xctrace`, an experimental capture of
part of the run, they also report FP32 (FP32+FP16 on the M1 Ultra) and, where the chip's
published memory bandwidth is known, external memory.

## Requirements

For NVIDIA:

- Linux, the NVIDIA driver, and a GPU from the list above.
- CUPTI 13.3 or newer. It comes with CUDA 13.3 and later. Without that, you can unpack
  NVIDIA's CUPTI archive in your home folder, with no root: `diescope setup` prints the
  command. Diescope looks for CUPTI in the CUDA toolkits, in
  `~/.local/share/diescope/cupti`, and in Python packages. `DIESCOPE_CUPTI` points it at
  any other copy.
- Permission to read the GPU's counters. By default the driver allows only administrators.
  Any one of these works:
  - The nvidia module option `NVreg_RestrictProfilingToAdminUsers=0`, which opens counters
    to every user once the module is reloaded or the machine rebooted.
  - The capability, with no reboot: `sudo setcap cap_sys_admin+ep "$(command -v diescope)"`.
    Your command still runs as you, without it. Installing the binary again removes it.
  - Root: `sudo "$(command -v diescope)" run -- <command>`. Your command runs as root too.

For AMD and Apple:

- AMD: Linux, an AMD GPU from above, ROCm's amd-smi and rocprofiler-sdk, and `CAP_PERFMON`
  or root.
- Apple: an Apple silicon Mac. GPU-Util needs nothing more; `--counters xctrace` needs full
  Xcode.

`diescope setup` checks each of these and prints the fix for anything missing. It changes
nothing except the chip data it downloads into `~/.cache/diescope` on a Mac.

## Install

```
cargo install diescope
```

The crate needs Rust 1.88 or newer. The `diescope` package on PyPI is a placeholder.

### Build from source

```
git clone https://github.com/diescope/diescope
cd diescope
cargo install --path . --locked
```

This puts the `diescope` binary in `~/.cargo/bin`, or in `DIR/bin` with `--root DIR`,
which you then add to your PATH. Building from the clone lets rustup fetch the toolchain
pinned in `rust-toolchain.toml`.

## Run

```
diescope run [--device N] [--interval-ms N] [--peaks FILE] [--counters xctrace] [--report DIR] -- <command> [args...]
```

- `--device N` measures GPU N, numbered as nvidia-smi or amd-smi numbers them. Your program
  picks its own GPU. On NVIDIA, set `CUDA_DEVICE_ORDER=PCI_BUS_ID` so CUDA numbers match.
- `--peaks FILE` reads Apple's published memory bandwidth per chip from FILE instead of the
  cached or built-in chip data; an invalid FILE stops the run before your command starts.
- `--counters xctrace` (Apple only) reads the chip counters. `--capture-s`, `--capture-at`
  and `--keep-capture` control the capture (`diescope run --help`).
- `--interval-ms N` samples every N ms, from 1 to 10. The default is 10, the only value AMD
  takes; Apple ignores it. On NVIDIA the counters are
  drained once a second and each drain drops its first sample, so longer samples would
  leave more of the run unmeasured.
- `--report DIR` writes four files to DIR, which must be new or empty. `report.json` has
  every number at full precision and, on NVIDIA and Apple, the counter behind each unit. In its command, an
  argument with a `/` keeps only what follows the last one, marked `…/`. `samples.csv`
  has one row per sample, and `gpu_util.csv` the GPU-Util readings over the run.
  `chart.csv` holds the GPU-Util and DIE-Util charts `diescope view` draws, one row per
  bin. The run ends by printing the `diescope view` command for DIR.

`diescope run` exits with your command's exit code, or 128 plus the signal that killed it.
It exits 2 when it can't start measuring, and 3 when the measurement or the report failed
after your command started. Ctrl-C, SIGTERM and SIGHUP go on to your command, and the
report says the run was stopped.

## View

```
diescope view FOLDER... [--out FILE]
```

Writes one HTML page of the report folders `run --report` wrote, and of every report
folder inside a FOLDER. Each run is labeled by its path from the FOLDER named and shows how
its command ended if it didn't exit 0, its command, its GPU, the headline numbers and notes
`run` printed, and a chart of GPU-Util and DIE-Util over the run. The page loads nothing
and runs no script, so it can be copied off a GPU machine and opened anywhere. `view`
prints the page's path and, on a desktop, opens it with `xdg-open`; over SSH or with no
display it only prints the path. It needs no GPU.

- `--out FILE` writes the page to FILE, replacing any file there. The default is
  `diescope/view/index.html` in your cache folder (`$XDG_CACHE_HOME`, else `~/.cache`).

## Accuracy

On NVIDIA, the hardware tests in `tests/gpu.rs` run known loads and check each unit against an answer
worked out without the counters: what the load executed, over the cycles the SM's own
counter says passed. They pass on a Tesla T4 and an RTX A5500. To run them:

```
DIESCOPE_GPU_TESTS=1 cargo test --release --test gpu
```

## Costs and limits

These are for NVIDIA, except memory use and one GPU a run.

- The sampler takes about a second of CPU time to start, then 10 to 20% of one core while
  the GPU is busy. Each run prints its own figure as Sampler CPU.
- The counters' hardware buffer is 512 MB of host memory, mapped by the driver for the
  run. `DIESCOPE_CUPTI_HW_BUFFER_MB` sets another size. A buffer too small overflows under
  load and stops the measurement.
- Diescope keeps every sample in memory for the summary: about 100 MB an hour at 10 ms.
- One client at a time can read a GPU's counters. Nsight Compute, Nsight Systems' GPU
  metrics, DCGM profiling and a second diescope all count. Diescope says so when it finds
  the counters taken.
- A run measures one GPU.
- In a container, the container needs `CAP_SYS_ADMIN`, or the host needs the module
  option.
- Not tried: MIG instances and vGPUs.

## Commands

- `diescope run`: measure one command.
- `diescope view`: write one HTML page of report folders.
- `diescope setup`: check what this machine needs for Diescope to read its GPUs' counters.

`diescope <command> --help` shows the options.

[Crate Badge]: https://img.shields.io/crates/v/diescope.svg
[Crate]: https://crates.io/crates/diescope
[License Badge]: https://img.shields.io/crates/l/diescope.svg
[License]: https://github.com/diescope/diescope/blob/main/LICENSE
[CI Badge]: https://github.com/diescope/diescope/actions/workflows/ci.yml/badge.svg
[CI]: https://github.com/diescope/diescope/actions/workflows/ci.yml
[Website]: https://diescope.com
[Changelog]: https://github.com/diescope/diescope/blob/main/CHANGELOG.md
[Contributing]: https://github.com/diescope/diescope/blob/main/CONTRIBUTING.md
[Report a bug]: https://github.com/diescope/diescope/issues/new
[Contact]: mailto:hi@diescope.com
