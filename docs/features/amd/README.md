# AMD MI300X

## Overview

Measure a command on an AMD Instinct MI300X (gfx942, SPX mode) with `diescope run`,
and write the same schema-1 report folder `run` writes on NVIDIA.
[report.rs](../../../src/run/report.rs) is the reference for every field. Read the
GPU's name, GPU-Util and HBM from amd-smi. Read the other four units and the
diagnostics from rocprofiler-sdk's device counting service.

## User stories

- *"How close did my kernel come to the MI300X's limit?"*
  `diescope run --report out -- ./train`, then read GPU-Util beside DIE-Util and
  the limiting unit, as on NVIDIA.
- *"Which number is which on this GPU?"* Read `report.json`: each unit names its
  key, its class and its note, and `notes` names the library versions and the HBM
  source.

## Scope

- In this repository: `run` on an MI300X, and `view` of the folder it writes.
- `diescope setup`'s AMD lines: [setup](../setup/).
- Out of scope: AMD GPUs other than the MI300X, partition
  modes other than SPX, and live hardware in CI.

## Design

- Open the GPU and number `--device` as
  [01_run_on_an_mi300x.feature](01_run_on_an_mi300x.feature) defines.
- Read the units and GPU-Util as
  [01_run_on_an_mi300x.feature](01_run_on_an_mi300x.feature) defines.
- Write the AMD report fields, units, diagnostics and CSV columns defined in
  [02_report.feature](02_report.feature).
- Write the notes defined in [03_notes.feature](03_notes.feature).
- Take the libraries a box has by the functions they offer, per
  [04_version_refusals.feature](04_version_refusals.feature).
- Refuse the GPUs, modes and readings in [05_errors.feature](05_errors.feature).
- Hold only the measured GPU, as the two-GPU scenario in
  [01_run_on_an_mi300x.feature](01_run_on_an_mi300x.feature) defines.
- Add no flag to `run`.

## Rollout

- [01_run_on_an_mi300x.feature](01_run_on_an_mi300x.feature): opening the GPU,
  `--device`, known work through the table, GPU-Util, whose work the counters
  see, and `--interval-ms`.
- [02_report.feature](02_report.feature): the `gpu`, `measurement` and `results`
  fields, the units and diagnostics, the CSV columns, and `view`.
- [03_notes.feature](03_notes.feature): each note an MI300X run adds to `notes`.
- [04_version_refusals.feature](04_version_refusals.feature): library capability,
  versions with no recorded run, and a missing library.
- [05_errors.feature](05_errors.feature): GPUs, modes and readings without a table.
- [06_calibrate.feature](06_calibrate.feature): `diescope calibrate` on an MI300X: the
  five units judged, the recorded run's verdicts, and the refusals.

## Recordings

Supply these MI300X recordings for the `@recorded` scenarios:

- Device counting reads at 100 ms of a known-work kernel, one each for scalar FMA,
  packed FMA, MFMA, LDS and a copy, and one of an idle GPU, each naming the time
  the kernel ran as its work window.
- amd-smi polls over an FMA kernel's start.

## Open questions

- The MI300X's own note text in [03_notes.feature](03_notes.feature) is `# Proposed`:
  the glitch filter, the HBM source, and the reasons samples are dropped.

## Related files

- The record: [report.rs](../../../src/run/report.rs)
- The report folder: [result_sharing](../result_sharing/README.md)
- The page: [local_view](../local_view/README.md)
