# Test data

- `m1ultra_fma.csv`: raw IOReport intervals from an M1 Ultra at a nominal 100 ms, read by
  `ioreport/tests.rs`.
- `m4max27_energy_channels.txt`: three energy channel lines, copied unchanged from the
  channel list of a capture on an M4 Max on macOS 27.2.1 under a full-duty Metal load.
- `m4max27_energy_deltas.txt`: the rows of that run's energy deltas for the same three
  channels, copied unchanged: 15 rows of one second each.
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
