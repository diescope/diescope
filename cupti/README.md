# CUPTI

This folder holds what it takes to call CUPTI and to check the metrics Diescope asks it for.

## Bindings

`src/collect/nvidia/cupti_sys.rs` is generated from NVIDIA's CUPTI headers by `gen.sh`. The
output is committed, so a normal build needs neither CUDA nor libclang. Regenerate it when
CUPTI's structs change. That needs `bindgen-cli`, libclang and the CUDA toolkit headers
(`CUDA_INCLUDE` points at them).

The layout is CUDA 13.3.1's. An older libcupti reads these structs differently and fails
with `CUPTI_ERROR_INVALID_PARAMETER`, so Diescope refuses it by version (`cupti/load.rs`).

## Recorded answers from CUPTI's host API

Two files in `src/collect/nvidia/testdata/` record what CUPTI says about each unit
table on every chip the table lists. CUPTI's host API answers from the chip name, so
recording needs no GPU. The tests in `units/tests.rs` read the files, and a table change
fails them until the answers are recorded again.

| File | One line per | Fields |
|---|---|---|
| `pm-passes.txt` | chip | chip, passes for the whole table, the table's metrics. PM sampling needs 1. |
| `pm-status.txt` | chip and metric | chip, `ok` or `invalid` or `deprecated`, the metric. |

To record them, build NVIDIA's `cupti_metric_properties` sample. It ships in the CUPTI
samples of the CUDA toolkit, under NVIDIA's license, so it isn't in this repository. Then
query it for each chip and metric list:

```sh
mpp --pm-sampling -pt 0 -c GA102 -m METRIC1,METRIC2
```

The line `Total number of passes for queried metrics in [...]: N` gives the passes. A count of 0
means CUPTI couldn't build a config from the names, which is how an unknown rollup or
submetric shows. `mpp --pm-sampling -pt 0 -c GA102 -o FILE` writes the chip's metric
table. A metric whose description says DEPRECATED is `deprecated`.

## Recorded CUPTI calls

`src/collect/nvidia/testdata/cupti/` holds recordings of a sampler's CUPTI calls, replayed
by the tests in `cupti/tests.rs`. Its README says how they were made.
