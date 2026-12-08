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

- `m4max_cal_proof/`: the folder `diescope calibrate --out` left on an M4 Max (Mac16,6,
  40-core GPU, macOS 27.2.1 (26B131), on AC power): per case (`full`, `step`, `half`,
  `copy-2048`, `copy-1024`) its `report.json`, `samples.csv`, `counters.csv` and
  `gpu_util.csv`, the load's `<case>.load.txt`, and the `calibration.json` record. Recorded
  2026-12-06 between 00:18 and 00:25 UTC by `cargo build --locked --release` from an
  archive of the public repository at 38121a32e18506dd47cc58bf6a88cb8013ea04a3 (sha256
  of the `git archive` 922d4c3e962b69d038ca5f7dd4e3b7d4f6c66dd60516e962da7ba1725eed4682;
  it had no `.git`, so the record has no `commit` field), then
  `./target/release/diescope calibrate --out "<new folder>"`, with rustc 1.99.0, swiftc `Apple Swift version
  6.4.2 (swiftlang-6.4.2.1.9 clang-2100.4.1.1)` (target `arm64-apple-macosx27.2.0`) and
  Xcode SDK 27.2. Build, calibrate and exit codes were all 0; the files are copied
  unchanged, `command` paths already elided to `…` by the report. The record's check table:
  fp32 pass (89.37% against 89.30%, +0.06 points, bound 4.47);
  edge pass (5.558 s against 5.564 s, -0.006 s, bound 0.1 s);
  idle pass (at most 0.41% powered, IOReport only: no counter bins before the step);
  half_duty reported (37.76% against 35.15%, +2.61 points, bound 1.76);
  copy_2048 reported (456.4 GB/s, 83.6% of 546, load 455.3 GB/s, +0.2%);
  copy_1024 reported (454.0 GB/s, 83.2%, load 453.1 GB/s, +0.2%);
  memory pass (implied peak spread 0.0%, lowest share 83.2%).
  The crate tests replay `copy-2048` and `copy-1024` as `Case::Copy`, and the whole folder
  through `replay`, against the verdicts in `calibration.json`
  (`src/collect/apple/calibrate/tests.rs`, `replays_to_its_record`).

- `m1ultra_cal_proof/`: the folder `diescope calibrate --out` left on an M1 Ultra
  (48-core GPU, macOS 27.2.1 (26B131)): per case (`full`, `step`, `half`, `copy-2048`,
  `copy-1024`) its `report.json`, `samples.csv`, `counters.csv` and `gpu_util.csv`, the
  load's `<case>.load.txt`, and the `calibration.json` record. Recorded 2026-12-06
  between 00:51 and 00:57 UTC by `cargo build --locked --release` from an archive of the
  public repository at 38121a32e18506dd47cc58bf6a88cb8013ea04a3 (sha256 of the `git
  archive` 922d4c3e962b69d038ca5f7dd4e3b7d4f6c66dd60516e962da7ba1725eed4682; it had no
  `.git`, so the record has no `commit` field), then
  `./target/release/diescope calibrate --out "<new folder>"`, with rustc 1.99.0 and swiftc
  `Apple Swift version 6.4.2 (swiftlang-6.4.2.1.9 clang-2100.4.1.1)`. Calibrate exited 0;
  the files are copied unchanged. The record's check table:
  fp32 pass (36.64% against 36.68%, -0.04 points, bound 1.83);
  edge pass (5.586 s against 5.600 s, -0.014 s, bound 0.1 s);
  idle pass (at most 2.48% powered, IOReport only: no counter bins before the step);
  half_duty reported (16.42% against 16.07%, +0.36 points, bound 1.50);
  copy_2048 reported (800.1 GB/s, 100.0% of 800, load 744.9 GB/s, +7.4%);
  copy_1024 reported (790.4 GB/s, 98.8%, load 736.1 GB/s, +7.4%);
  memory pass (implied peak spread 0.0%, lowest share 98.8%).
  Its unit is FP32+FP16 and its unit table `xctrace:m1-ultra`. The crate tests replay the
  whole folder through `replay` against the verdicts in `calibration.json`, and read its
  copy loads and full-duty run (`src/collect/apple/calibrate/tests.rs`,
  `replays_to_its_record`, `the_m1_ultra_runs_read_their_fp32_fp16_and_memory`).
- `m1ultra_full/`: the files `./target/release/diescope run --counters xctrace
  --capture-s 5 --report "<folder>/after-run" -- ./probe_load_bin` wrote on the same M1
  Ultra, straight after that calibrate run, under the record it wrote (the run's label
  reads "validated, FP32+FP16, External memory peak unconfirmed"): `report.json`,
  `counters.csv`, `diagnostics.json`, `gpu_util.csv`, `samples.csv` and the command's
  stdout, which was empty. The `diescope` binary is the one `cargo build --locked
  --release` made from the same archive as above; its own hash was not recorded and is
  not reproducible across machines. `probe_load_bin` is the Metal load
  `src/collect/apple/probe_load.m`, linked with `probe_main.c` (in this folder, three
  lines: it calls `diescope_probe_load` with its stop flag, 12.0 s and 1u<<20 threads),
  built with `xcrun clang -fobjc-arc -O2 -o probe_load_bin src/collect/apple/probe_load.m
  src/testdata/m1ultra_full/probe_main.c -framework Metal -framework Foundation`. Its sha256 is
  50b5088c3edacd99164d3a64863b90255eb3ea9d8e1de49ddda8acae0710ade5, recorded when it was
  built; the run used that file, without a rebuild or a second hash. The run took 12.3 s,
  with the 5 s capture covering 32.4% of it: DIE-Util 13.7%, limiting unit FP32+FP16. The
  files are copied unchanged. The crate tests replay it through the unit table and compare
  the kept bins and DIE-Util with the report's (`src/collect/apple/units/tests.rs`,
  `the_m1_ultra_capture_keeps_the_bins_it_kept_and_reads_the_unit_it_reported`;
  `src/fixtures.rs:m1ultra_full`).
