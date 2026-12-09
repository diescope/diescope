---
schema: 8
diescope: "0.4.0+113.96bec84"
commit: "96bec844293da9d6100ec0b8c1ee19b69c8c6f57"
build:
  rustc: "rustc 1.99.0 (b940084d7 2026-09-28)"
method: 6
run_type:
  kind: "single"
series: null
die_util_algorithm:
  name: "max-compute-memory"
  status: "experimental"
created: "2026-10-15T23:46:53Z"
label: null
privacy: "scrubbed"
command:
  line: "sh -c 'exec \"$CALIBRATE_LOAD\" \"$@\" >\"$CALIBRATE_LOAD_OUT\" 2>&1' sh step 16 5.5"
  exit_code: 0
  signal: null
  stopped: false
  stopped_by_signal: null
hardware:
  gpu: "Apple M4 Max (40-core GPU)"
  chip: "Apple M4 Max"
  vendor: "apple"
  vendor_index: 0
  unit_counts: {}
  architecture: "G16X"
  unit_table: "xctrace"
  driver: "macOS 27.0.1"
  memory_bytes: null
  power_limit_w_min: null
  power_limit_w_max: null
  dynamic_boost: {"active": null, "max_w": null, "base_tgp_w": null, "tgp_w": null}
  power_source: "unknown"
  throttle_reasons: null
  sm_clock_min_mhz: 338.0
  sm_clock_mean_mhz: 1522.1119452341807
  sm_clock_max_mhz: 1578.0
  mem_clock_min_mhz: null
  mem_clock_mean_mhz: null
  mem_clock_max_mhz: null
  clock_interval_ms: 100
collection:
  device: 0
  chip_source: "xctrace (experimental, captured window)"
  chip_source_status: "experimental"
  gpu_util_source: "ioreport-gpuph"
  gpu_util_tool: "powermetrics"
  gpu_util_resolution_pct: null
  gpu_util_fallback: null
  interval_ms: 10
  interval_ms_measured: 100.0
  drain_ms: null
  duty: null
  t_start_unix_ms: 1792108013534
  elapsed_s: 16.221675
  sampled_s: 7.9
  gpu_util_coverage_pct: 100.0
  chip_notes: ["Experimental: chip counters from an xctrace capture, 0.5 to 9.2 s after the counters started, at most 10 s; DIE-Util covers that window only. Apple's counter path is undocumented", "After the run, xctrace took 79.0 s more to stop and save its trace. The export then took 472 s and 1329 s of CPU, after the run: a 575 MiB trace and 4340 MiB of counter values", "9 of the capture's 100 ms bins were left out: 9 not wholly within the run and the capture's limit, 0 with a counter from fewer ring buffers than the chip has, 0 missing a counter, 0 without IOReport", "The xctrace capture started 2 s into the run (requested), 4.1 s (actual), for at most 10 s. Clock and power readings paused for 2.0 s while xctrace started"]
  chip_tool_version: "xctrace version 27.0 (27A266a)"
  chip_tool_profile: 13
chart:
  bin_s: 0.5
measurement_cost:
  counters_on_pct: 48.70027293728915
  slowdown_pct: null
  basis: "not measured for an xctrace capture, which has no control run"
  measured_on: null
  measured_with: null
  measured_power: null
  measured_power_limit_w_min: null
  measured_power_limit_w_max: null
  not_measured_reason: "not measured for an xctrace capture, which has no control run"
  sampler_cpu_s: 178.980069
window: null
workload:
  id: "custom"
  command_hash: "5a7f17f7fcfb57d29fff95b5008b3495ed2145276b0885c667bf4c74ef0f6233"
hygiene:
  other_gpu_processes: null
  other_graphics_processes: null
  unattributed_gpu_processes: null
  note: "macOS doesn't list the processes using the GPU"
  virtual_machine: null
  power_limit_change_explained: null
  clock_jumps: []
expected:
  ceiling: null
  nominal: null
  burst: null
  source: null
  method: null
  window: null
results:
  gpu_util_pct: 97.29830247272551
  gpu_util_note: null
  die_util_pct: 86.72597188282604
  compute_util_pct: 86.72597188282604
  memory_util_pct: null
  engine_util_pct: null
  chip_coverage_pct: 48.70027293728915
  chip_coverage_scheduled_pct: 48.70027293728915
  chip_coverage_gate: "partial"
  gpu_util_whole_run_pct: 64.20436248659544
  limiting_unit: "fp32"
  limiting_unit_name: "FP32"
  limiting_class: "compute"
  limiting_unit_note: null
  util_gap_points: 10.572330589899465
  util_gap_note: null
  headroom_pct: 13.274028117173955
  headroom_idle_points: 2.70169752727449
  headroom_active_points: 10.572330589899465
  split_note: null
  units:
    fp32: 86.72597188282604
  unit_names:
    fp32: "FP32"
  units_available_pct: {}
  diagnostics:
    fp16: 0.000025519353516875395
    integer_and_conditional: 10.863478432435079
    integer_and_complex: 0.04238187685528157
    l1_busy: 0.001357909808281067
    alu: 48.80533338663815
    last_level_cache_busy: 0.4076523083172901
    mmu_busy: 0.4038703201665431
    fp32_limiter: 96.36805370309038
    fp16_limiter: 0.00003910264972050392
    integer_and_conditional_limiter: 16.281773472443568
    integer_and_complex_limiter: 0.07774329710641516
    l1_limiter: 0.0013579108893405228
    last_level_cache_limiter: 0.4197962911975534
    mmu_limiter: 0.4143663256507967
    gpu_powered: 97.15959689521976
  diagnostic_names:
    fp16: "FP16"
    integer_and_conditional: "Integer and conditional"
    integer_and_complex: "Integer and complex"
    l1_busy: "L1 busy"
    alu: "ALU"
    last_level_cache_busy: "Last level cache busy"
    mmu_busy: "MMU busy"
    fp32_limiter: "FP32 limiter"
    fp16_limiter: "FP16 limiter"
    integer_and_conditional_limiter: "Integer and conditional limiter"
    integer_and_complex_limiter: "Integer and complex limiter"
    l1_limiter: "L1 limiter"
    last_level_cache_limiter: "Last level cache limiter"
    mmu_limiter: "MMU limiter"
    gpu_powered: "GPU powered"
  unit_parts: {}
  unit_recipes:
    fp32: {"metric":"F32 Utilization"}
  diagnostic_recipes:
    fp16: {"metric":"F16 Utilization"}
    integer_and_conditional: {"metric":"Integer and Conditional Utilization"}
    integer_and_complex: {"metric":"Integer and Complex Utilization"}
    l1_busy: {"metric":"L1 Cache Utilization"}
    alu: {"metric":"ALU Utilization"}
    last_level_cache_busy: {"metric":"Last Level Cache Utilization"}
    mmu_busy: {"metric":"MMU Utilization"}
    fp32_limiter: {"metric":"F32 Limiter"}
    fp16_limiter: {"metric":"F16 Limiter"}
    integer_and_conditional_limiter: {"metric":"Integer and Conditional Limiter"}
    integer_and_complex_limiter: {"metric":"Integer and Complex Limiter"}
    l1_limiter: {"metric":"L1 Cache Limiter"}
    last_level_cache_limiter: {"metric":"Last Level Cache Limiter"}
    mmu_limiter: {"metric":"MMU Limiter"}
    gpu_powered: {"metric":"IOReport GPUPH"}
  unit_notes:
    fp32: "FP32: Instruments' F32 Utilization, a percent of the FP32 peak per powered GPU cycle, times the share of the time the GPU was powered. Checked on the M1 Ultra: an FMA loop at the top clock read 36.62% against 36.77% by its own FLOP count; at half duty it read 33.21% against 32.26% predicted at the live clock. FP16 isn't counted on this chip. Its known-load check isn't known to have passed on this chip, or the chip's counters lack F16. Where the chip has F16 Utilization, it is a diagnostic."
  unit_flags: {}
  rates_per_s: {}
  rate_units: {}
  rates_note: "no unit's rate is counted on this GPU"
  display:
    gpu_util: "97.3%"
    die_util: "86.7%"
    compute_util: "86.7%"
    memory_util: "n/a: no memory unit on this GPU"
    engines: "n/a: no engine could be read in the sampled time"
    limiting_unit: "FP32"
    limiting_class: "compute-limited"
    util_gap: "10.6 percentage points"
    headroom: "13.3%"
    idle: "2.7 percentage points"
    active: "10.6 percentage points"
    gpu_util_coverage: "100.0%"
    chip_coverage: "48.7%"
    gpu_util_whole_run: "64.2%"
    units:
      fp32: "86.7%"
    units_available:
      fp32: "100.0%"
    rates: {}
    power_limit: "n/a: power limit couldn't be read"
    measurement_cost: "Counters: 48.7% of the run, an xctrace capture. Measurement cost: not measured (for an xctrace capture, which has no control run). xctrace CPU: at least 178.98 s, start to save; xctrace began saving its trace during the run. xctrace saves its trace after the capture window. Slowdown during trace saving is not measured."
    gpu_util_name: "GPU-Util (powermetrics)"
    sm_clock: "338 to 1578 MHz, mean 1522 MHz"
    mem_clock: "n/a: clock couldn't be read"
    calibration: "unvalidated: no calibration file for this GPU model, driver, and method"
    throttle_reasons: "n/a: not reported"
calibration:
  status: "unvalidated"
  note: "no calibration file for this GPU model, driver, and method"
  file: null
  file_sha256: null
  file_schema: null
  method: null
  commit: null
  date: null
  quick: null
  units:
    fp32: "not_calibrated"
  ceiling_pct: {}
---
