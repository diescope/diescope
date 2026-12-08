# Apple silicon

## Overview

On a Mac, `diescope run` reads GPU-Util, the GPU clock and GPU power from IOReport with
nothing to install, and the whole run's memory traffic from IOReport's DCS histogram as a
diagnostic (`src/collect/apple/ioreport.rs:decode`, `traffic_over`). With full Xcode,
`run --counters xctrace` adds the chip counters for a short window through Apple's
`xctrace`, and with them an experimental DIE-Util for that window
(`src/run.rs:validate_capture`; `src/collect/apple/units.rs:CHIP_LABEL`). `diescope
calibrate` on a Mac runs a known-load check of FP32, and of External memory where the
chip's table has it, and writes the calibration record `run` reads
(`src/calibrate.rs:mac_in`; `src/collect/apple/calibrate.rs:check`).

## What `run` reads without counters

- GPU-Util is IOReport's GPU performance-state residency: the powered states over all
  states (`src/collect/apple/ioreport.rs:decode`).
- The clock and GPU power come from the same reads (`ioreport.rs:span`, `means_over`).
  Power is one Energy Model channel for the whole run, chosen by
  `src/collect/mod.rs:window_channel`.
- Where the energy reads 0 throughout a run in which the GPU was powered, `results.gpu_power_w`
  is null and a note says so; the CSV's energy cells keep what was read
  (`src/run/report.rs:zero_energy`).
- A run without a capture carries the note "chip counters: none" and has no DIE-Util
  (`src/run/report.rs:NO_CHIP_MAC`).
- `gpu_util.csv` on a Mac run has three more columns, `gpu_clock_mhz`, `gpu_powered_ticks`
  and `gpu_energy_mj`, so the clock and the power can be recomputed from the folder
  (`src/run/report.rs:gpu_util_csv`).
- The tools: GPU-Util, clock, power and traffic need nothing installed. The chip counters
  need full Xcode, for `xctrace`; `diescope setup` on a Mac reports Developer Mode, full
  Xcode and `xctrace` (`src/setup.rs:apple_lines`).

## Memory traffic over the whole run

- Each IOReport interval also reads the `PMP` / `DCS BW` / `AMCC RD+WR` histogram: samples
  counted in 32 GB/s bins (`src/collect/apple/ioreport.rs:DCS_BIN_GBS`).
- An interval's rate is the bin midpoints weighted by their sample counts, and the run's
  rate is those rates weighted by each interval's time inside the run, so the resolution is
  half a bin, 16 GB/s (`ioreport.rs:dcs_gbs`, `traffic_over`;
  `src/collect/mod.rs:memory_traffic_over`).
- The share is given only for a chip with a published peak, against that peak
  (`src/collect/apple/units.rs:published_peak_gbs`, `PEAKS`). A rate within the resolution
  of 0 reads "under 32 GB/s" (`src/run/render.rs:traffic_note`).
- With no channel the note says IOReport has no such channel on this Mac; with samples in
  under 90% of the run, or none, the note says so and gives no rate
  (`src/collect/apple/mod.rs:NO_DCS`, `MIN_DCS_COVERAGE`, `NO_DCS_SAMPLES`).
- `report.json` holds `results.memory_traffic_gbs` and `results.memory_traffic_share_pct`,
  and `dcs.csv` holds each interval's histogram, so the rate can be recomputed
  (`src/run/report.rs:report_json`, `dcs_csv`). It is a diagnostic: it enters no DIE-Util
  (`src/collect/mod.rs:MemoryTraffic`).

## The capture

- `--counters xctrace` records for `--capture-s` seconds, 1 to 20 (`src/run.rs:validate_capture`;
  `src/run/capture.rs:MAX_CAPTURE_S`). `--capture-at S` starts it S seconds into the run;
  without it the capture starts before the command (`src/run/capture.rs:capture_due`).
- The options need `--counters xctrace`, and `--counters xctrace` reads Apple GPUs on macOS
  only (`src/run.rs:validate_capture`).
- Diescope reads the counters from the trace's own store, falls back to `xctrace export`
  when the store is not a layout it knows, and the save note says which read was used
  (`src/collect/apple/xctrace_chip.rs:read_capture`, `save_note`).
- The first capture on a chip, GPU core count, macOS and `xctrace` records 1 s with each
  candidate counter profile and caches the one that gives the counters. A brief GPU load
  runs beside each probe recording (`src/collect/apple/xctrace.rs:profile`, `profile_in`,
  `system_load`; `src/collect/apple/probe_load.m`). When no candidate gives F32
  Utilization the run stops and names what each candidate gave, and the probe's records
  stay in the cache folder (`xctrace.rs:no_profile`, `probe_dir`).
- A run folder from a capture adds `counters.csv`, `xctrace.log` and `diagnostics.json`
  (`src/run/report.rs:write`; `xctrace_chip.rs:diagnostics_json`). `--keep-capture DIR`
  keeps the trace, its template and its log in DIR, which must be new or empty; a capture
  that stops or fails moves its files there too (`src/collect/mod.rs:check_keep_dir`;
  `xctrace_chip.rs:move_to`; `xctrace.rs:keep_scratch`).
- A 100 ms bin is left out when it lies outside the run, or is at an edge of the counter's
  rows and holds under 95% of the counter's typical row count. Otherwise it counts when
  every unit's counter is in it and IOReport covers at least half of it
  (`src/collect/apple/units.rs:analyze`, `FULL_ROWS`, `powered_over`). The result is
  partial when the bins that count cover under 90% of the run, and `run`'s first line says
  so (`src/run/render.rs:ran`; `src/metrics.rs:MIN_CHIP_COVERAGE`).
- A stop while `xctrace` records or saves gives a report with no chip counters
  (`src/run/capture.rs:XCTRACE_CUT_BY_STOP`).
- The capture's notes give the counter window and the capture limit, the bins left out and
  why, where the capture began and how long its start paused the clock and power readings,
  and how long `xctrace` took to stop and save after the run (`src/run/capture.rs:notes`,
  `left_out_note`).

## Units by chip

Each unit's value in a bin is the counter's mean over the bin times the share of the bin
the GPU was powered (`src/collect/apple/units.rs:analyze`).

- The compute unit is chosen by chip and GPU family: FP32+FP16, the F32 and F16 counters
  summed, for a checked chip (the M1 Ultra, family G13X) whose counters have both, at any
  core count; FP32 alone otherwise, and its note says the calibration note tells whether
  `calibrate` checked it (`units.rs:unit_for`, `FP16_CHECKED`, `FP32_FP16`, `FP32_ALONE`).
  The M1 Ultra's unit table is `xctrace:m1-ultra` (`units.rs:table_key`).
- External memory is chosen by chip and core count: the M4 Max with 40 GPU cores and the
  M1 Ultra with 48 have a `PEAKS` row; a chip or core count with none has no memory unit
  (`units.rs:PEAKS`, `peak_for`).
- ALU Utilization, the limiter counters, the cache and MMU busy counters and the GPU's
  powered share are diagnostics, outside DIE-Util (`units.rs:DIAGNOSTICS`, `LIMITERS`,
  `POWERED`).
- External memory reads the chip's bandwidth counters, which count GiB/s, converted to
  GB/s and read against Apple's published memory bandwidth for the chip and core count: 546
  GB/s on the M4 Max (`GPU Bandwidth`), 800 GB/s on the M1 Ultra (`GPU Read Bandwidth` plus
  `GPU Write Bandwidth`) (`units.rs:PEAKS`, `GB_PER_GIB`). Its note names the counters, the
  peak and the check; a chip with no published figure has no memory unit
  (`units.rs:peak_for`).
- DIE-Util is, for each kept bin, the larger of the busiest compute unit and the busiest
  memory unit, time-weighted over the kept bins (`src/dieutil.rs:of_sample_classes`).
- With a capture, `measurement.chip_source` is "xctrace (experimental, captured window)"
  (`units.rs:CHIP_LABEL`).

## The known-load check

`diescope calibrate` on a Mac takes only `--out DIR` (`src/calibrate.rs:mac_in`). It
compiles the embedded `load.swift` with `swiftc`, then runs `run --counters xctrace
--capture-s 10 --capture-at 2` once per case, one report folder each in DIR
(`src/collect/apple/calibrate.rs:LOAD_SOURCE`, `build_load`, `measure_with`).

- Cases: full duty (`fma 16 1`), a step of 16 s with the first 5.5 s idle, half duty
  (`fma 16 0.5`), and, when the full-duty report names a memory unit, two copy loads over
  buffers of 2048 and 1024 MiB (`calibrate.rs:Case::load_args`, `STEP_TOTAL_S`,
  `STEP_IDLE_S`, `COPY_LOADS`).
- The judging reads each folder's `report.json`, `samples.csv`, `counters.csv` and
  `gpu_util.csv` and the load's printed lines (`calibrate.rs:read_run`).
- The load's times are placed on the run's clock through the report's `t_start_unix_ns`; a
  report without it cannot be judged (`calibrate.rs:read_report`).
- FP32 at full duty: the judged seconds are the load's whole seconds, from its second
  second on, that lie wholly inside the kept bins, at least three. The expected FP32 (%) is
  100 x TFLOPS x 10^12 / (cores x 256 x clock in MHz x 10^6), with the load's TFLOPS over
  those seconds and the clock `gpu_util.csv`'s, weighted by powered ticks. It passes within the larger
  of 1.5 points and 5% of the expected value (`calibrate.rs:fp32_numbers`, `judged_clock`,
  `MIN_SECONDS`, `FLOPS_PER_CORE_CYCLE`, `TOLERANCE_PT`, `TOLERANCE_REL`).
- The step: the first bin whose F32 row count is above half the full-duty level must start
  within one 100 ms bin of the load's step time (`calibrate.rs:judge_step`, `BIN_S`).
- Idle: over at least 1 s of IOReport intervals before the step the GPU must be powered
  under 5% of each interval, and every counter bin before the step must read FP32 under
  0.1% and not be powered all of the bin (`calibrate.rs:judge_idle`,
  `IDLE_POWERED_MAX_PCT`, `IDLE_FP32_MAX_PCT`, `MIN_IDLE_S`).
- External memory: each copy load's wall rate over the judged seconds is read against the
  unit's column. The peak each load implies must agree within 3%, and each load must read at
  least 80% of the published peak (`calibrate.rs:judge_copy`, `judge_memory`,
  `MEMORY_MIN_PCT`; `src/calibrate/judge.rs:IMPLIED_PEAK_SPREAD`).
- Half duty is reported, not judged; with fewer than three whole seconds covered it says so
  (`calibrate.rs:judge_half`).
- Exit 0 when every judged check passed, 1 when one failed, 2 when one cannot be made or a
  tool is missing; a run that fails or cannot be read leaves no record
  (`calibrate.rs:exit_status`, `cannot_run`).

## The record

- A schema 7 record in the calibrations folder `run` reads, with a copy as
  `calibration.json` in `--out` (`src/calibrate.rs:mac_in`;
  `src/calibrate/record.rs:build_apple`).
- The FP32 entry combines the FP32, step and idle verdicts, and the memory entry takes the
  memory verdict: pass, fail or inconclusive. Each entry carries `peak_unconfirmed: true`,
  and its ceiling comes from the run (`record.rs:build_apple`).
- `known_load` holds the swiftc version, `establishes_peak: false`, and the step and idle
  verdicts (`record.rs:build_apple`).
- The load runs at its own throughput, so a pass says FP32 reads that load right, not that
  the chip reaches its peak (`record.rs:build_apple`, `known_load`).

## What depends on the record

A Mac run carries the calibration note and reads "unvalidated" until a record fits: the same
GPU name, driver and unit table, and the same recipe for each checked unit
(`src/calibrate/lookup.rs:fits`, `RECORD_SCHEMA`). The note is judged on the units in the
run's table and on each unit the Apple source knows for the chip that the table lacks:
the compute unit and External memory (`src/collect/apple/units.rs:known_unit_names`).
A known unit the table lacks reads "not calibrated", so a chip with FP32 alone reads
partial, never validated (`src/calibrate/lookup.rs:describe`).

## Tests

- Replay: `DIESCOPE_CALIBRATE_RECORDING=apple:<folder>` on the fake device judges a folder
  of run folders in place of running loads (`src/collect/fake.rs:apple_replay`;
  `src/collect/apple/calibrate.rs:replay`). The replay tests are in
  `src/collect/apple/calibrate/tests.rs` (`replays_to_its_record`) and the label tests in
  `src/calibrate/lookup/tests.rs` (`replayed_note`); `cargo test --release --bin diescope
  calibrate::` runs both.
- Recordings and where they come from: `src/testdata/README.md`,
  `src/collect/apple/testdata/README.md`, `src/calibrate/testdata/README.md`.

The scenarios are in [01_run_on_a_mac.feature](01_run_on_a_mac.feature),
[02_capture.feature](02_capture.feature),
[03_known_load_check.feature](03_known_load_check.feature) and
[04_errors.feature](04_errors.feature).
