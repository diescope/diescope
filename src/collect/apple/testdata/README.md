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
  table the tests use was read on macOS 26.6.2, from the same tree's `pstates.py`. The
  compiler version was not recorded.
- Source: ported from the project's earlier development tree (not public), with the
  probe `ioreport_raw.c`.
- Workload: `load`, a Metal program built from a `load.swift` of that tree, as it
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
- Source: the capture folder `2026-11-15-apple-step1/m4max/energy/` of the project's
  earlier development tree (not public); the two files are cut from its `channels.txt` and `deltas.txt`.
- Workload: `load fma 20` from `load.swift` (sha256
  `1ecc85574d18bf298fce6d8dead78f6cc04f796550b08ef7e58037e9a6ce870e`), kept at
  `~/apple-step1/load.swift` on the M4 Max. The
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
