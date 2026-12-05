# AMD MI300X

`diescope run` on an AMD Instinct MI300X (gfx942, SPX mode) reads GPU-Util from amd-smi and
the chip counters from rocprofiler-sdk's device counting service, and reports DIE-Util over
the run as it does on NVIDIA. The scenarios are in `01_run_on_an_mi300x.feature` (counts and
GPU-Util), `02_report.feature` (report), `03_version_refusals.feature` and
`04_errors.feature` (refusals). The tests are `cargo test amd`.

## Which GPU opens

- `collect::open` tries NVIDIA first and falls back to AMD where NVML counts no GPU or can't
  load (`src/collect/mod.rs:pick`). With neither, the error is `NO_GPU`.
- `--device N` is amd-smi's index (`src/collect/amd/mod.rs:open`).
- A GPU has a table only when amd-smi reports gfx942 and a name with "MI300X"
  (`src/collect/amd/units.rs:has_table`) and a PCI device ID of 0x74a1 or 0x74b5
  (`src/collect/amd/mod.rs:refusal`). Anything else is refused with its name, and the
  device ID where that differed.
- An MI300X whose rocprofiler-sdk agent has other than 8 XCDs (a partition mode other
  than SPX) is refused when the sampler starts, with "MI300X device has N XCD; table: 8
  (SPX)" (`src/collect/amd/rocprof/sdk.rs:init_tool`). KFD lists a partitioned GPU as
  several nodes, so the child is not pinned (`src/collect/amd/kfd.rs:partitioned`).
- amd-smi without an HBM reading is refused (`src/collect/amd/mod.rs:need_hbm`).

## Readings

- GPU-Util is amd-smi's `gfx_activity`, polled. A poll has no timestamp, so each is booked
  to the time since the previous poll and to at most 1 s before it
  (`src/collect/amd/smi/device.rs:MAX_PERIOD_NS`). `measurement.gpu_util_source` is
  `amdsmi-polls` (`src/collect/amd/smi/device.rs:util_label`).
- The chip counters are read in the sampler child, as on NVIDIA
  (`src/collect/amd/mod.rs:open_sampler`, `src/collect/sampler/child.rs:serve`). The child
  is pinned to the GPU with `ROCR_VISIBLE_DEVICES` from KFD's topology
  (`src/collect/amd/kfd.rs:child_pin`). Each sample is the difference of two cumulative
  reads (`src/collect/amd/rocprof/counting.rs`). `measurement.chip_source` is
  `rocprofiler-device` (`src/collect/amd/units.rs:CHIP_LABEL`).
- HBM keeps its own read interval: each amd-smi reading covers the time since the one
  before it, and a sample's HBM is the readings' values weighted by how long their
  intervals overlap the sample's counter interval, not the value read after the counter
  call (`src/collect/amd/rocprof/counting.rs:HbmRead`, `hbm_over`, `Shared::tick`). A new epoch
  (sampling started again) clears the accumulator's baseline, so the first reading after a
  pause is dropped, not a mean over the pause
  (`src/collect/amd/rocprof/counting.rs:Shared::start`, `src/collect/amd/smi/hbm.rs:restart`).
- `--interval-ms` below 10 is refused, since HBM comes from a firmware accumulator that
  ticks every 1 ms (`src/collect/amd/units.rs:check_interval`).

## Units

The table key is `gfx942` (`src/collect/amd/units.rs:table_key`). Each value is a percent of
the peak at the live clock, with the counters summed over 8 XCDs
(`src/collect/amd/units/calc.rs:UNIT_CALCS`):

| Unit | Kind | Reads | Peak |
|---|---|---|---|
| Matrix | Tensor key | MFMA busy cycles | 4 a CU a clock |
| Vector (FP32, int) | FP32 | every vector ALU instruction | 1.63 a CU a clock |
| L2 | L2 | vector-cache requests at 64 bytes | 128 bytes a channel a clock, 128 channels |
| LDS | LDS | cycles without bank conflicts | 1 a CU a clock |
| HBM | DRAM | amd-smi's HBM utilization | none; amd-smi's own 100% |

(`src/collect/amd/units.rs:UNITS`, `src/collect/amd/units/calc.rs`.) Matrix keeps the
stable key `tensor`, and its report meaning names the MFMA matrix cores, not the Tensor
Cores (`src/collect/amd/units.rs:MATRIX_MEANING`, `src/run/report.rs:units_json`). The Vector and L2
notes say their peak isn't confirmed. A packed FMA counts once, so it reads about 58% at its
full rate (`src/collect/amd/units.rs:UNITS`). The diagnostics GPU busy, CU busy, FP32
instructions, DRAM (L2 to fabric) and Clock vs rated sit outside DIE-Util
(`src/collect/amd/units.rs:DIAGNOSTICS`). Int/logic, L1, Load/store and Tensor have no
row of their own. An idle GPU reads 0 on every unit
(`src/collect/amd/units/calc.rs:sample_values`).

HBM is the increase of amd-smi's `mem_activity_acc` over its tick count, where the metrics
layout was checked (libamd_smi 26.2). Elsewhere it is `umc_activity`, a running average of
about 100 ms. A note names the source
(`src/collect/amd/smi/hbm.rs`, `src/collect/amd/units.rs:hbm_note`).

## Version gates

Both libraries load at runtime, so one binary runs with or without ROCm.

- rocprofiler-sdk 1.1.0 only, patch included. The layouts the code reads were probed over the
  1.1.0 headers (`src/collect/amd/testdata/rocprof-abi-1.1.0-headers.txt`, with its probe
  `rocprof-abi-probe.c`) and are checked by
  `src/collect/amd/rocprof/sdk/tests.rs:the_1_1_0_headers_probe_agrees_with_the_recorded_layout`. Another version is refused with its version
  in the message (`src/collect/amd/rocprof/sdk.rs:TESTED_VERSIONS`, `check_version`). A
  library that can't load names the file (`open_lib`).
- libamd_smi majors 25 and 26. The version is resolved and checked before any
  other function is looked up, so an unsupported major is refused with its major in the
  message even where it lacks the other functions, and before `amdsmi_init`
  (`src/collect/amd/smi/mod.rs:Smi::load`, `check_version`, `supported_major`).
- `diescope setup` reports the same two versions and KFD's GPU nodes
  (`src/setup/amd.rs:lines`). The section shows only where there is AMD hardware
  evidence: a KFD GPU node, or a GPU amd-smi lists. A machine without it, an NVIDIA-only
  one with an unsupported amd-smi included, has no AMD section and no AMD failure. A KFD
  GPU keeps the section when libamd_smi is missing, and the line names the ROCm fix
  (`src/setup/amd.rs:lines`, `ROCM_FIX`).

## Calibration

No calibration record fits an MI300X, so its report reads `unvalidated`
(`src/calibrate/lookup.rs:NONE`).
