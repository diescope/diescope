# Recorded runs

- `m4max_step_*`: the step run's files from an M4 Max (40-core GPU, macOS 27.0.1, xctrace
  27.0 (27A266a), counter profile 13), recorded 2026-10-15 (report created 23:46:53 UTC) by
  the build at the public revision 96bec844293da9d6100ec0b8c1ee19b69c8c6f57:
  `m4max_step_report_front.md` (the report's front matter), `m4max_step_load.txt` (the
  load's output for `step 16 5.5`: idle for 5.5 s, then the FMA load), `m4max_step_samples.csv`,
  `m4max_step_counters.csv` and `m4max_step_gpu_util.csv`. Copied unchanged. The crate tests
  read them for the idle bounds (`src/collect/apple/calibrate/tests.rs`,
  `the_recorded_m4_max_step_passes_and_sets_the_idle_bounds`).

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
