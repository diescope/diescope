# Changelog

Release numbers move at milestones. `diescope --version` prints the release number. Before 1.0, the middle number moves when results could change or reports gain fields (method version, report schema, unit tables, a new vendor or run mode). The last number moves for fixes that change neither.

## Unreleased

- H100 and A10 L1 rows measured: `calibrate`'s compute 9.0 and 8.6 L1 rows come from three H100 PCIe runs (99.77 to 99.90%) and three A10 runs (99.75 to 99.77%), 2026-12-05, each at 1.00 wavefronts per SM per cycle, and are no longer marked as copied from Blackwell. The ceiling stays 90. `gh100_full_l1.json` and `ga10x_a10_full_l1.json` record one run of each. Only the B200 (10.0) L1 row is still a starting value.
- A100 L1 row measured: `calibrate`'s compute 8.0 L1 row comes from three A100-SXM4-40GB runs (2026-12-05), which read 99.71% at 1.00 wavefronts per SM per cycle, and is no longer marked as copied from Blackwell. The ceiling stays 90. `ga100_full_l1.json` records one of those runs.
- L40S L1 row measured: `calibrate`'s compute 8.9 L1 row comes from three L40S runs (2026-12-05), which read 99.76% at 1.00 wavefronts per SM per cycle, and is no longer marked as copied from Blackwell. The ceiling stays 90. `ad10x_full_l1.json` records one of those runs.
- B300 L1 row measured: `calibrate`'s compute 10.3 L1 row comes from two B300 SXM6 runs (2026-12-05), which read 99.64% at 1.00 wavefronts per SM per cycle, and is no longer marked as copied from Blackwell. The ceiling stays 90. `gb110_b300_l1.json` records one of those runs.
- `diescope calibrate` runs the L1 workload on compute capability 8.0, 8.6, 8.9, 9.0, 10.0 and 10.3 as well as 12.0, where it skipped L1 for want of a row. The new rows start at the 12.0 row's 90% ceiling and say so as a starting value copied from Blackwell, not yet measured on that chip; the first run on each chip sets them. A record from those chips now keeps every L1 load's counts whatever the verdict, and a failing L1 on one shows as `partial; fail: L1`. No existing recording, reading or record changes.
- NVIDIA chip counters: a unit reading from -1% up to 0% is clamped to 0 and its sample is kept, where the whole sample was discarded. Below -1% and over 200% a sample is still discarded. On chips whose FP32 reading idles a hair below zero (GB205 under integer or tensor loads), samples that were discarded now count, so a run's averages and `calibrate`'s sample coverage can move. Readings of every recorded run are unchanged.
- `report.json` is schema 2 (was 1) and gains `method` (1) and a `calibration` block: `label`, `record` and `method`, the calibration record's label (validated, partial or unvalidated, as `calibrate` describes it, such as `validated, L2 peak unconfirmed`), file name and method. `run` adds the label as a note, so `view` shows it. `view` reads schema 2 only. L1 stays out of the label until a chip has an L1 calibration.
- `diescope calibrate` accepts compute capability 10.0 and 10.3 (B200, B300, GB300) on the `Blackwell GB100` table. Its starting rows for Int/logic, Load/store, Tensor and L2 are Hopper's values, stated as placeholders; the first run on each chip sets them. No other chip, reading or record changes.
- `diescope calibrate` is back: it checks the chip counters against work Diescope counts itself, per unit (FP32, DRAM, Int/logic, Load/store, Tensor, L2), and writes a calibration record, schema 7. It refuses compute 10.x and 7.5 GPUs. `DIESCOPE_CALIBRATE_RECORDING` replays a recorded run on the fake device.
- The Blackwell data-center chips GB100, GB102, GB110 and GB112 have a unit table, `Blackwell GB100`, for compute capability 10.0 and 10.3. It measures each unit and diagnostic as Hopper's table does, except L2, which counts the sectors the SMs sent. `run` stopped on these chips before.
- `diescope calibrate` has an L1 workload, a 128-bit shared-memory copy judged against the wavefronts it launches, as Load/store is against its warp instructions. A calibration record with an L1 verdict lists L1 in its label; records without one read as before.
- B300 rows measured: `calibrate`'s compute 10.3 rows for Int/logic, Load/store, Tensor and L2 come from one B300 SXM6 run (2026-12-04), not from Hopper's values. Tensor counts 8 pipe-cycles an MMA, and L2's lower bound is 55. Two recordings are added: that run and an A10 run recorded before L1 had rows.

## 0.5.0 (2026-11-30)

Diescope is now for NVIDIA GPUs on Linux only, with three commands: `run`, `view` and `setup`.

- Removed: the `agent`, `settings`, `bench`, `compare` and `calibrate` commands, Apple and AMD support, the CPU meter, and the CUPTI recording mode (`DIESCOPE_CUPTI_RECORD`). `run` loses `--label`, `--calibration`, `--window`, `--counters`, `--duty`, `--duty-teardown` and the capture options. A run now needs the chip counters.
- `run --report DIR` writes `report.json` (schema 1), `samples.csv`, `gpu_util.csv` and `chart.csv`. `gpu_util.csv` holds the GPU-Util readings over the run; weighted over `samples.csv`'s times, they give `report.json`'s GPU-Util. `chart.csv` holds the bins `view` draws, one row per bin. In `report.json`'s command, an argument with a `/` keeps only what follows the last one, marked `…/`, so no folder above a path's last part reaches the report and a script cut short reads as cut. `report.json` replaces the Markdown report and its front matter, and keeps its fields in a fixed order.
- `run --interval-ms` takes 1 to 10. The counters are drained once a second and each drain drops its first sample, so longer samples lost more of the run: 10% at 100 ms, all of it at 1000 ms.
- `diescope view FOLDER... [--out FILE]` writes one HTML page of report folders, and of every report folder inside a FOLDER. Each run is labeled by its path from the FOLDER named and shows how its command ended if it didn't exit 0, its command, GPU, the headline numbers and notes `run` printed, and a chart of GPU-Util and DIE-Util over the run. Each of the chart's bins is worked out as `run` works out the run. The page loads nothing and runs no script, and `view` reads only `report.json`, `samples.csv` and `gpu_util.csv`, each a regular file. Without `--out` the page goes to `diescope/view/index.html` in the cache folder. `view` prints the page's path and, on a desktop, opens it with `xdg-open`; over SSH or with no display it only prints the path. `run --report DIR` ends by printing the `diescope view` command for DIR.
- Turing's DRAM is the bytes read and written over the peak bandwidth from NVML. Its percent counter read about half the true share on a T4.
- Diescope finds a CUDA 13 libcupti in the CUDA toolkits, in `~/.local/share/diescope/cupti`, in Python packages, and under `sudo` in the invoking user's home. It loads libcupti's companion libraries from libcupti's own folder. A libnvperf_host from an older CUDA on the library path paired with a newer libcupti and failed with `CUPTI_ERROR_INVALID_PARAMETER`.
- `diescope setup` checks NVIDIA only. It accepts a process that holds `CAP_SYS_ADMIN`, as root does and as a binary given the capability with `setcap` does, and suggests the capability as a fix that needs no reboot.
- Report files are no longer synced to disk before their rename. On a busy disk the sync added seconds to the end of a run. A link at a report file's temporary path is replaced, not written through.
- `tests/gpu.rs` runs known loads on a real GPU with `DIESCOPE_GPU_TESTS=1`. They pass on a T4 and an RTX A5500.
- The crate needs Rust 1.88. It said 1.89, and libloading needs 1.88.
- `--version` prints the release number alone, and reports record no commit. The build script that stamped the commit is gone.
- New unit, L1: the SM's L1 data path, read as the LSU data pipe's wavefronts over their peak. Load/store counts the instructions issued, not the bytes L1 moves, so a kernel held back by shared-memory bandwidth read low: 128-bit shared loads read DIE-Util about 50% on an RTX A5500 and 25% on a T4 while Nsight Compute's L1/TEX throughput read about 100%. On Turing the counter is doubled, since every load and store tried on a T4 topped out at half its peak. Reports gain the `l1` unit and `samples.csv` an `l1_pct` column.

## 0.4.4 (2026-10-19)

This release stays in the 0.4 series despite the report schema change from 7 to 8. This is an exception to the versioning rule above.

- License: Diescope is licensed under Apache-2.0. This replaces the all-rights-reserved placeholder from 0.4.0.
- Apple reports say what GPU-Util and Active each measure and why they differ. In the Apple report table, GPU-Util is powered, non-idle time, Idle is the complement, and Active but underused is the gap using that GPU-Util. NVIDIA's wording is unchanged. The Active line notes that capture slows the run. The L1 Cache Utilization definition says its meaning is unverified. No number changes.
- Apple Active share prints over covered time at 95% state-table coverage or more. Reports show covered and kept durations; `gpu_state_summary.csv` adds `covered_pct` and `denominator_ns`.
- `run` and `bench` no longer list the xctrace capture flags in `--help`, except `bench --captures N`, which stays so that `0` (no captures) can be found. The flags still work.
- `diescope --help` says that on Apple, `run` reports GPU-Util and the clock, and that DIE-Util is in testing.
- The Apple capture cost line no longer gives a save slowdown figure. It says the slowdown during trace saving is not measured.
- Apple xctrace reports now show Active time as a percentage of kept counter time beside GPU-Util. The line is labeled 'in testing'. Existing metrics are unchanged. The report folder keeps the state intervals in `gpu_state.csv` and the result in `gpu_state_summary.csv`.
- `diescope calibrate` on a Mac runs a known GPU load under `run --counters xctrace` and checks FP32 at full duty, a step from idle to full duty, and the idle level. It needs Xcode and swiftc. `load.swift` gains a `step` mode.
- Apple xctrace now includes whole bins beyond the capture time limit when every counter has at least 95% of its typical row count. Reports count outside-run, partial and missing bins. In `counters.csv`, `outside_run` replaces `outside_run_or_capture_limit`; `partial_rows` is new; a `rows` column, the export's row count per counter per bin, is added last.
- Report folders now include manifest.json with file sizes, SHA-256 hashes, build details and recorded tool versions. Apple xctrace reports also include counters.csv with every counter per bin, including excluded bins and missing samples. Reported numbers are unchanged. NVIDIA and AMD counter exports remain deferred.
- Apple reports show Utilization and Limiter readings for the limiting unit as executed and attempted work. Available Limiter readings also appear in `samples.csv` and report diagnostics. Headline metrics are unchanged. Report schema 7 to 8: `compare` reads a schema 7 report against a schema 8 one, with a note.
- Apple capture cost lines now state that xctrace began saving during the run. Saving can finish after the run. Saved reports remain unchanged.
- `run --keep-capture DIR` keeps xctrace files and a manifest on macOS, including when a run stops or fails. Requires `--counters xctrace`. `probe/apple/duty-sweep.sh --keep-capture DIR` keeps one capture per case.
- Added `diescope setup` to check GPU measurement prerequisites for Apple, NVIDIA, and AMD. It prints fixes for missing prerequisites without changing system settings.

## 0.4.0 (2026-10-13)

- License: the Apache-2.0 license is replaced by an all-rights-reserved placeholder ("No license is granted") until a license is decided.
- The Python package now points to the CLI: `diescope` prints the version and says to install the Rust crate with `cargo install diescope`.
- `calibrate` writes its calibration file through the shared atomic writer. The temporary file is named `<file>.tmp.<pid>.<n>` (it was `<file>.partial<pid>`), it is synced before the rename, and a failed write removes it.
- CLI errors name invalid options and values. Unknown settings no longer panic. Missing option values and zero sampling intervals are refused. No command exits 2.
- Percent differences now read as percentage points in CLI output, reports, Prometheus HELP, and docs. Field and metric names are unchanged.
- Method 6, all vendors. DIE-Util measures the compute and memory system. Each catalog unit has a class (docs/units.json lists it): compute (tensor, fp32, fp16, fp32_fp16, int_logic, int_complex, load_store), memory (l1, lds, l2, dram) or engine (video_encode, video_decode). Per sample, Compute is the busiest compute unit, Memory the busiest memory unit, and DIE-Util the larger of the two. Engines count toward none of them. They get their own line, Engines, the busiest one.
  - A value changes only on a run where an engine was the busiest unit. The recorded 4K HEVC encode falls from DIE-Util 93.8% to 4.2% (Compute 0.1%, Memory 4.2%, Engines 93.7%), and its gap goes from -85.4 to +4.2 percentage points, with the headroom split now shown. The recorded llama.cpp generate run stays at 52.1%. Its Compute reads 48.2% and Memory 45.1%, and DIE-Util is above both because the limit alternates.
  - The limiting unit is the busiest compute or memory unit, and reports say its class ("compute-limited" or "memory-limited"). An engine is never the limiting unit, so the "limiting unit is a video engine" note on the headroom split is gone.
  - Report schema 6 to 7, bench summary schema 4 to 5 and agent schema 6 to 7. New fields: `compute_util_pct`, `memory_util_pct`, `engine_util_pct` and `limiting_class` in reports (also in the steady window's results, and as `compute_util`, `memory_util`, `engines` and `limiting_class` in `results.display`) and in agent chip records; summary.json adds `compute_util`, `memory_util`, `engine_util` and `limiting_class` ("compute", "memory" or "mixed" when rounds differ) per workload; summary.csv and summary.md add rows for the first three, and runs.csv gains their columns after `die_util_pct`. summary.md says "Measurement cost: not measured." where a workload has no cost result. Prometheus gains `diescope_compute_utilization_percent`, `diescope_memory_utilization_percent`, `diescope_engine_utilization_percent` and `diescope_limiting_class{class="compute"|"memory"} 1` (no series while nothing limits). `die_util_algorithm.name` is `max-compute-memory` (was `max-unit`), still experimental.
  - `compare` refuses a method 5 report against a method 6 one, and the message says why. It reads report schemas 3 to 7. Results recorded under method 5 aren't recomputed.

- Report schema 5 to 6, bench summary schema 3 to 4, and agent schema 5 to 6 rename the fields below. CSV columns use the new names. Measured values and method 5 stay the same. `compare` reads reports with schemas 3 to 6. Recorded files keep their original names.

  | Old | New |
  |---|---|
  | `stranded_pct` | `headroom_pct` |
  | `stranded_idle_points` | `headroom_idle_points` |
  | `stranded_active_points` | `headroom_active_points` |
  | `display.stranded` (report front matter) | `display.headroom` |
  | Prometheus `diescope_stranded_capacity_percent` | `diescope_headroom_percent` |

- bench: `suite_hash` and `env_hash` split. Before that, `suite_hash` also covered labels, pins, and build tools, and there was no `env_hash`. The work and the software didn't change, so results under the old hash map to the new ones:

  | Suite | Old `suite_hash` | New `suite_hash` | `env_variant` | `env_hash` |
  |---|---|---|---|---|
  | 1 | a62a31066c06e1f0 | 7dde2c8c2fc5ae7d | nvidia | 7190423983e3777a |

- `run` stopped by a signal writes its report marked stopped, and kills a command that ignores the signal (SIGTERM after 5 s, SIGKILL 5 s later). Two front matter fields added, `command.stopped` and `command.stopped_by_signal`, with no schema version bump.
- Agent, laptops: with counters off, an idle NVIDIA GPU can runtime-suspend. Any NVML query wakes a suspended GPU for about 20 s (measured on the RTX 5070 Ti laptop, `bench/results/rtx5070ti-laptop-2026-10-10-suspend/`), so after 60 s idle with no holder (and only where `runtime_status` reads and `power/control` is `auto`) the agent stops querying for a probe window (the GPU's `autosuspend_delay_ms` plus 10 s, at least 30 s), reading only sysfs `runtime_status`. If the GPU suspended, the agent stays quiet until it is active again; if not, it polls as usual and retries after 5 minutes, doubling to 1 hour. New fields `device.suspended_s` and `device.unread_s` (seconds of the record suspended, and left unread; null where the status can't be read). While either applies the readings are null and `processes` is empty. `idle_streak_s` advances by idle read time plus suspended time, never by unread time. Opening the counters waits for a suspended GPU to wake, and shutdown drops them without a CUPTI call. The start line's `collector.suspended_source` names the status file and whether it was read, the back-off and the window. With counters on, behavior is unchanged and a laptop GPU won't suspend. Additive; no schema change.
- Method 5, Apple only. On the M1 Ultra, the one chip where FP16's known-load check passed, `run --counters xctrace` counts FP32 and FP16 together: DIE-Util's unit is FP32+FP16, slug `fp32_fp16`, F32 Utilization plus F16 Utilization against the nominal peak. On the M1 Ultra the two behaved as one budget in known-load tests. Other chips of its GPU family (G13X: M1 Pro, M1 Max) weren't run, so they keep FP32 alone. On a mixed or FP16-heavy workload, DIE-Util now counts the FP16 work: a saturating FP16 load that read under 0.1% reads about 84% (bench/results/apple-m1ultra-fma-sat-2026-10-08).
  - The parts are shown separately, never as units and never as the limiting unit. They show as rows under the unit in the report's unit table, a sentence in summary.md's captures section, and the new `results.unit_parts` map (each part's key to its unit's; `{}` without parts).
  - `fp32` and `fp32_pct` keep meaning F32 Utilization alone in every report: on the M1 Ultra they're the FP32 part, a diagnostic. FP16 stays `fp16`.
  - docs/units.json has a table for each (`apple:xctrace:m1-ultra`, `apple:xctrace`), the catalog gains `fp32_fp16`, and recipes gain `sum_of`. An Apple capture's report names its table in `hardware.unit_table` (`xctrace:m1-ultra` or `xctrace`).
  - Other Apple chips count FP32 alone, with a note saying so. NVIDIA and AMD numbers don't change. Their reports say method 5 and gain an empty `unit_parts`, and `compare` treats method 4 and 5 reports as different methods on every vendor.
- Reports: `collection.t_start_unix_ms`, the run's t=0 on the wall clock to the ms. Every run-relative time in the folder counts from it, so another clock's record, such as a load's own log, can be placed against the samples. `created` gives only the second. Additive; no schema change.
- bench summaries: where a control run measured a workload's cost, summary.md's line on the rates' cost points to it instead of run's "Slowdown not measured on this GPU model". Each workload's cost text, in summary.md and in summary.json's `what`, gives the measured sampling interval where every counted run measured one (14.5 ms on the A100, to the 10 ms requested).
- bench install: a dropped connection no longer fails the model download. It resumes with an HTTP Range request, up to 5 tries with waits of 2, 4, 8 and 16 s, then checks the size and SHA-256 as before. A `.part` left by a failed install is resumed by the next one.
- Apple: `bench run --captures N` takes N xctrace captures per workload after the counted rounds (default 5, 0 for none), in passes of one per workload. summary.json goes to schema 2 on every vendor; only `die_util_capture` changes shape. It is the mean over the captures with a value, with `sd`, `n`, `ci95_low`, `ci95_high` and a `captures` list, one entry per capture with its `capture_pass` and `status`, and each workload gains `captures_planned`. `die_util_capture.status` (the chip source's status) is now `chip_source_status`, at the top and in each capture; each capture's `status` is its outcome: done, failed, stopped or not_run. `--captures` takes at most 10. Readers of the old single-capture shape check `schema`. Capture reports move from `<id>/capture` to `<id>/capture-p<pass>`, and captures.csv gains a `capture_pass` column.
- NVIDIA, method 4: each counter drain's first sample is dropped on every chip, and unit readings below 0 or above 200% are discarded, both counted in the notes. Reports from method 3 stay labeled method 3. The agent now refuses `poll_ms` below 500 with chip counters on an NVIDIA GPU, and an existing settings file with a lower value stops it at startup.
- Apple: opt-in `run --counters xctrace` short capture (`--capture-s`, default 5, at most 10), experimental. DIE-Util from FP32 only, captured window only. Reports carry `collection.chip_source_status: experimental` and say "Experimental" in the title. xctrace's save after the window can slow a command still running; the cost line says so.

## 0.3.0 (2026-10-07)

First tagged release. Earlier builds reported 0.0.1 (Rust) and 0.0.2 (Python).

The crates.io 0.3.0 package was built from a later commit than `v0.3.0`. It includes the Rust changes listed under 0.4.0 and carries the Apache-2.0 license.

- Method 3 and report schema 3: run type (single, repeated, sustained), workload class, expected baselines (null until measured), structured hygiene, unit tables per architecture, `die_util_algorithm: max-unit` (experimental).
- NVIDIA: Turing, Ampere (GA10x and GA100), Ada, Hopper and Blackwell unit tables. Only the RTX 5070 Ti Laptop GPU (GB205) has been run.
- AMD: MI300X (gfx942) collector from amd-smi and KFD counters, in testing.
- Apple: GPU-Util and clock from IOReport. Opt-in `run --counters xctrace` short capture in progress, experimental.
- Bench: suite v1 with `suite_hash` and `env_hash`, repeated and sustained runs, summary.json with 95% intervals, measured cost from counters-off control runs.
- Hygiene: other GPU processes, virtual machine, clock jumps, NVIDIA Dynamic Boost and whether it explains a power-limit change.
- Agent: schema 3 with its own measured overhead; identifying labels off by default.
- Reports name their chip source status (`collection.chip_source_status`).
- Versioning: one version across Rust and Python, with a build suffix from git; check.sh fails when the version files disagree.
