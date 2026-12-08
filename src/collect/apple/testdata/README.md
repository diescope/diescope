# Test data

Every recording below was ported unchanged from the project's earlier development tree
(not public). Where a fact was not recorded, the entry says so.

## `m1ultra_fma.csv`

- What: raw IOReport intervals from an M1 Ultra at a nominal 100 ms, 131 rows: 2 s idle,
  `load fma 4`, `load fma 3 0.3` (30% duty), then idle, read by `ioreport/tests.rs`.
  Columns: `dt_ns`, GPU energy in mJ, then the GPUPH residency of each state in
  ticks of about 24 MHz.
- Capture command: `ioreport_raw 100 COUNT > raw.csv`, built with
  `clang -O2 -o ioreport_raw ioreport_raw.c -framework CoreFoundation -lIOReport`. `COUNT`
  was not recorded; the file has 131 rows.
- Versions: the macOS version of the capture was not recorded. The M1 Ultra frequency
  table the tests use was read on macOS 26.6.2, with a script of that tree that prints the
  GPU's frequency states. The compiler version was not recorded.
- Source: ported from the project's earlier development tree (not public), with the
  probe `ioreport_raw.c`.
- Workload: `load`, a Metal program built from a Swift source of that tree, as it
  stood when the file was recorded. `load fma SECONDS [DUTY]` runs FP32 fused multiply-add chains for SECONDS
  seconds, 16 independent FMAs per thread iteration, and with a DUTY idles after each
  dispatch so the GPU is busy about that share of the time. So `load fma 4` runs the
  chains at full duty for 4 s, and `load fma 3 0.3` for 3 s at about 30% duty. The
  path of the built binary and the swiftc version were not recorded.

## `m4max27_energy_channels.txt` and `m4max27_energy_deltas.txt`

- What: three Energy Model channel lines (lines 311, 312 and 328 of the capture's
  `channels.txt`), and the rows of its `deltas.txt` for those channels: 15 rows of one
  second each, in mJ. `GPU` reads 0 in every row.
- Capture command: `energy_delta 15` (a C program that prints every Energy Model
  channel's delta each second; 15 is its default row count, and the command line itself
  was not recorded), built with the Xcode toolchain's `clang`; the clang version was not recorded. Which program wrote
  `channels.txt` was not recorded; `ioreport_list` was built in the same session.
- Versions: macOS 27.2.1 (build 26B131) on an M4 Max, Mac16,6, with a 40-core GPU.
  Xcode's version was not recorded; diescope 0.4.5 was the build under test.
- Source: the energy capture folder of the M4 Max session of 2026-11-15 in the project's
  earlier development tree (not public); the two files are cut from its `channels.txt` and `deltas.txt`.
- Workload: `load fma 20` from the Swift source of the same program (sha256
  `1ecc85574d18bf298fce6d8dead78f6cc04f796550b08ef7e58037e9a6ce870e`), kept on the M4 Max. The
  folder's `exit.txt` lists the `deltas`, `raw` and `load` steps in that order within a
  26 s session, so the load ran during the deltas by inference; no file records
  that. The binary's path was not recorded.

## The DCS recordings

- `m4max_dcs_idle.csv`, `m4max_dcs_copy.csv`, `m4max_dcs_generate.csv`: the first 20
  intervals of IOReport's `PMP` / `DCS BW` / `AMCC RD+WR` on an M4 Max (40-core GPU,
  macOS 27.2.1), each cut from a 101-interval recording at a nominal 100 ms (the
  intervals ran 108 to 149 ms). Columns: `dt_ns`, then the samples counted in each 32 GB/s
  bin; headers as recorded, bin names padded with spaces.
  - Tool: `ioreport_dcs.c` in this folder, built with
    `clang -O2 -fblocks -o ioreport_dcs ioreport_dcs.c -framework CoreFoundation -lIOReport`
    (no compiler output) and run as `./ioreport_dcs 100 100 > dcs_NAME.csv`.
  - `m4max_dcs_idle.csv`: nothing running.
  - `m4max_dcs_copy.csv`: a Metal copy load of 16 buffers at one pass per second, run
    under `diescope run --counters xctrace --capture-s 10 --capture-at 2`. The probe
    started 4 s after the run began. The load binary, a Swift program built on
    2026-11-16, is 103,400 bytes with sha256
    `1268e0dec7df374bc8394c8b541c52d904becb216d6c70bffbd5c5f860daef65`; its source is
    18,724 bytes with sha256
    `1ecc85574d18bf298fce6d8dead78f6cc04f796550b08ef7e58037e9a6ce870e`. The compiler
    version that built it was not recorded.
  - `m4max_dcs_generate.csv`: `llama-bench` generating tokens, run under
    `diescope run --counters xctrace --capture-s 10 --capture-at 5` with
    `-p 0 -n 256 -r 5 -ngl 99 -fa 1 -b 2048 -ub 512 -t 1 -o md`. The probe started 7 s
    after the run began. llama.cpp commit `11fe02151f79c41d0d4af7da708755d73b9c0da6`
    (`version: 0.5.0-dev (build 11382, commit 11fe02151)`, Metal, Release); model
    Qwen2.5-7B-Instruct-Q4_K_M.gguf, 4,683,074,240 bytes, sha256
    `65b8fcd92af6b4fefa935c625d1ac27ea29dcb6ee14589c55a8f115ceaaa1423`.
  - Source: ported from the project's earlier development tree (not public), recorded
    2026-11-19. The macOS version of all three is 27.2.1.

- `m4max_dcs_synthetic.csv`: SYNTHETIC, hand-built from the channel layout: 10 intervals in
  bin 0 (idle), 10 across bins 12 and 13, 10 split between bins 6 and 7; counts, not a
  recording.
- `ioreport_dcs.c`: the probe above; not built or run by cargo.
- `ioreport_gpuph.c`: the same probe reading `GPU Stats` / `GPU Performance States` /
  `GPUPH`. Each row is `dt_ns`, the tick sum over all states, then each state's
  residency. Built with
  `clang -O2 -fblocks -o ioreport_gpuph ioreport_gpuph.c -framework CoreFoundation -lIOReport`
  and run as `./ioreport_gpuph INTERVAL_MS ROWS`; not built or run by cargo.
  - Zero-sum attempt, 2026-12-05, M4 Max on macOS 27.2.1, GPU idle: `./ioreport_gpuph 0 200`
    and `./ioreport_gpuph 1 200`, 201 rows each. No row had a zero tick sum. With no wait
    between reads (`dt_ns` 76,500 to 163,292) the sums ran 1,836 to 3,910; with a 1 ms
    wait (`dt_ns` 1.6 to 3.0 ms) they ran 38,322 to 68,753. A delta with no residency
    never appeared, so the all-zero refusal in `tests.rs` replays a hand-built interval,
    not a recording.

## `m1ultra_counter_info.xml`, `m1ultra_counter_values.xml`, `m1ultra_store_values.xml` and `m1ultra_store.trace/`

- What: one M1 Ultra (48-core GPU, 64 GB) GPU Counters capture, read by the xctrace
  readers. `m1ultra_counter_info.xml` is the `gpu-counter-info` export, 17 counters,
  copied unchanged (`xctrace_parse/tests.rs`, `xctrace_template/tests.rs`,
  `xctrace_store/tests.rs`). `m1ultra_counter_values.xml` is a cut of the
  `gpu-counter-value` export, 2,448 rows (`xctrace_parse/tests.rs`).
  `m1ultra_store.trace/` is the capture's `.trace` bundle cut to the four counter
  stores the store reader opens (`indexed-store-2`, `-28`, `-106`, `-107`) and the
  uniquing strings; the store files are zlib-compressed. `m1ultra_store_values.xml` is
  the `gpu-counter-value` export of the same capture, 1,632 rows, which
  `xctrace_store/tests.rs:the_recorded_store_reads_as_its_export_does` compares bin by
  bin against the bundle.
- Capture command: not recorded. The exports came from `xctrace export` on the
  capture's trace; the export command line was not recorded either.
- Workload: not recorded. A full-duty FP32 load was running on the GPU in the captures
  of that series, but which one produced these files was not recorded.
- Versions: macOS 27.0.1, Xcode 27.0, xctrace 27.0 (27A266a), from the notes of the
  series' other captures on the same machine; the files themselves carry no version.
  The cut tool and the Diescope build that cut them were not recorded.
- Source: ported from the project's earlier development tree (not public).

## The bin recordings read by `units/tests.rs`

All are ported unchanged from the project's earlier development tree (not public). Where
that tree did not record a fact, the entry says so.

- `m4max_copy_full_bins.csv`, `m4max_copy_full_powered.csv`, `m4max_copy_half_bins.csv`,
  `m4max_copy_half_powered.csv`: the kept bins (`start_ns`, counter id, mean, samples,
  incomplete samples, rows) and the powered share of each (`start_ns`, `powered_pct`) of a
  Metal buffer-copy load on an M4 Max, at full and at half duty. Recorded 2026-11-19 in
  the same session as the DCS recordings above, under `diescope run --counters xctrace`;
  that session's DCS recordings name macOS 27.2.1, and these files did not record a
  version of their own. Not kept: the capture command line, and the load's copy arguments
  beyond the folder names `e5-copy16-1` and `e5-copy16-05` (a 16-buffer copy, duty 1 and
  0.5). Not re-recorded.
- `m4max_generate_bins.csv`, `m4max_load_bins.csv`: the kept bins of the FP32 counter (id
  14) and the GPU Bandwidth counter (id 76) from a `llama-bench` generate run and an FMA
  load run on an M4 Max, recorded 2026-11-19 under `diescope run --counters xctrace`. Each
  file is a cut of a run's counters, and no tool in this repository writes that cut. Not
  kept: which of the generate session's captures the bins come from, the cut tool, and
  the macOS version. Not re-recorded.
- `src/testdata/m4max_step_counters.csv`: the `counters.csv` of an M4 Max step run
  (2026-10-15): per-bin FP32 counter sample counts, with whether each bin was kept
  under the rule of that day. The macOS version and the command were not recorded.
- `m1ultra_window_bins.csv`, `m4max_window_bins.csv`: per-bin counter means
  (`start_ns`, counter id, mean, samples, incomplete samples, rows) of one capture
  window on each chip. For these two, the capture command, versions and workload were
  not recorded.
- `m1ultra_sat_bins.csv`: F32 and F16 Utilization means of M1 Ultra saturation cases
  (`case`, `f32_mean`, `f16_mean`, `powered`). Not kept: the capture command, the
  versions and the workload. Not re-recorded.
- `m4max_counter_info.xml`: the `gpu-counter-info` export of an M4 Max capture;
  `m4max_limiter_values.xml`: a `gpu-counter-value` export of an M4 Max capture that
  includes the Limiter counters. Command, versions and workload were not recorded.
- `m1ultra_reused_values.xml`: export form. Counter 0, accelerator 4294971679, sample
  index 252165: its 8 real rows from an M1 Ultra 10 s capture's last ticks (rings 4, 7, 5,
  6 at 12.85263 s, rings 3, 2, 1 at 12.85272 s, ring 0 at 14.05983 s). Sample index 252166
  is SYNTHETIC: 8 rings of 0 at 12.853 s, because the cut holds no whole neighbour for
  counter 0. The capture command, versions and workload were not recorded.
