# Recorded runs

- `m4max_full/`, `m4max_generate/`: the files `diescope run --counters xctrace` wrote on
  an M4 Max (40-core GPU, macOS 27.2.1, xctrace 27.2 (27B52), counter profile 13): the
  report, `counters.csv`, `diagnostics.json`, `gpu_util.csv`, `samples.csv` and the
  command's stdout. Each was recorded with `--capture-s 10`; the folder's other flags and
  the load's build were not recorded.
  - `m4max_full/`: an FMA load (`load fma 20 1`: 20 s, its output in `stdout.txt`),
    recorded 2026-11-18.
  - `m4max_generate/`: a `llama-bench` token-generation run of a 7B Q4_K_M model
    (`-n 256 -r 5 -ngl 99 -fa 1`), recorded 2026-11-19.
  - In both `report.json` files the `diescope.commit` field (the build that wrote them)
    is masked with forty zeros; the recorded value named a build that is not in this
    repository, and nothing asserts on the field. Paths in `command` were already replaced with
    `<dir1>` and `<dir2>` in the recording.

- `m4max_cal_full/`, `m4max_cal_half/`, `m4max_cal_step/`: the folders `diescope calibrate`
  on a Mac kept for its known-load runs on an M4 Max (40-core GPU, macOS 27.2.1, xctrace
  27.2 (27B52)): report, `counters.csv`, `diagnostics.json`, `gpu_util.csv`,
  `samples.csv` and the load's stdout. All three were recorded 2026-11-19 from a build
  that is not in this repository; its swiftc version was not recorded.
  - `m4max_cal_full/`: `fma 16 1`, the FMA load at full duty for 16 s.
  - `m4max_cal_half/`: `fma 16 0.5`, the same load at half duty.
  - `m4max_cal_step/`: `step 16 5.5`, idle for 5.5 s, then the FMA load.
  - In the three `report.json` files the `diescope.commit` field is masked with forty
    zeros: the recorded build is not reachable from the public branches. Paths in `command` were already
    replaced with `<dir1>` and `<dir2>` in the recording.

- `m4max_cal_proof/`: the folder `diescope calibrate --out` left on an M4 Max (40-core GPU,
  macOS 27.2.1, xctrace 27.2 (27B52)): per case (`full`, `step`, `half`, `copy-2048`,
  `copy-1024`) its `report.json`, `samples.csv`, `counters.csv` and `gpu_util.csv`, the
  load's `<case>.load.txt`, and the `calibration.json` record. Recorded 2026-12-05 between
  18:03 and 18:11 (UTC-5) on lando, by `cargo build --locked --release` and
  `./target/release/diescope calibrate --out /tmp/apple-cal-r2` at revision
  19619ac8d5463ca4a600eae054b064f095bfdfad (the head of `feat/pub-apple-calibrate` on
  5eef314d, fetched from the public repository), swiftc `Apple Swift version 6.4.2
  (swiftlang-6.4.2.1.9 clang-2100.4.1.1)`, target `arm64-apple-macosx27.2.0`. Both exits
  were 0; the files are copied unchanged, `command` paths already elided to `…` by the
  report. The record's check table:
  fp32 pass (89.36% against 89.30%, +0.06 points, bound 4.46);
  edge pass (5.599 s against 5.561 s, +0.038 s, bound 0.1 s);
  idle pass (at most 0.40% powered);
  half_duty reported (37.71% against 35.11%, +2.60 points, bound 1.76);
  copy_2048 reported (456.5 GB/s, 83.6% of 546, load 455.8 GB/s, +0.1%);
  copy_1024 reported (454.0 GB/s, 83.1%, +0.2%);
  memory pass (implied peak spread 0.1%, lowest share 83.1%).
  The `commit` field of `calibration.json`, 19619ac8, names the branch head the proof ran
  at; the squash landing replaces that commit, and it stays as public-tree history.
  The crate tests replay `copy-2048` and `copy-1024` as `Case::Copy`, and the whole folder
  through `replay`, against the verdicts in `calibration.json`; `tests/calibrate.rs` replays
  it through the binary on macOS.
