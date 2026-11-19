# Recorded CUPTI calls

Each file is one PM sampler's CUPTI calls after setup: one JSON line per call, with CUPTI's
result code and outputs, in the format `fixture.rs` reads. The tests in `cupti/tests.rs`
replay them through `PmSampler`.

A replay checks what Diescope does with CUPTI's answers: the order of calls, decode's flags
and error codes, the image-full and overflow handling, and the samples that come out. It
doesn't run CUPTI, so CUPTI's own decoding and metric evaluation, and the layout of the
structs passed to it, are only exercised on a GPU, by `tests/gpu.rs`.

All four were recorded on an RTX 5070 Ti Laptop GPU (GB205), driver 610.57.04, CUDA 13.3.1.

| File | What it shows | Recorded in |
|---|---|---|
| `normal.jsonl` | A GEMM workload at the default 10 ms interval. Samples run back to back, with one 0.4 µs overlap. | a run |
| `image_full.jsonl` | The same workload with room for 4 samples in the counter data image, so it fills on every drain. Samples decoded after a reset mostly come back with no duration (see `replay_image_full`). In production the image holds 10 s of samples for `run` (`image_samples`). A drain that stalls longer than that does the same, so `run`'s output and the report say "counter buffer filled (room for N samples); M samples lost their timing". | a run |
| `overflow.jsonl` | A 1 MB hardware buffer drained every 4 s. Decode fails with `CUPTI_ERROR_OUT_OF_MEMORY` (8), not the overflow flag. | a development run, with drains four seconds apart (`run` drains every second) |
| `interval_1ms.jsonl` | An idle GPU at a 1 ms interval. Decodes stop with reason 0 ("other"). | a development run |

## How they were made

The binary had a recording mode, `DIESCOPE_CUPTI_RECORD=DIR`, that wrote each sampler's calls
to `DIR/cupti-gpu0-<pid>-<n>.jsonl`. It isn't in the binary any more; `git log -S
DIESCOPE_CUPTI_RECORD` finds the last commit that has it. These ran from the repository root
on that build, with counters open to the user, and a 2 s GEMM in place of `sleep` for `normal`
and `image_full`:

```sh
# normal
DIESCOPE_CUPTI_RECORD=DIR target/release/diescope run -- sleep 1
# image_full
DIESCOPE_CUPTI_RECORD=DIR DIESCOPE_CUPTI_RECORD_MAX_SAMPLES=4 \
  target/release/diescope run -- sleep 1
# interval_1ms
DIESCOPE_CUPTI_RECORD=DIR target/release/diescope run --interval-ms 1 -- sleep 0.3
```

`overflow` was recorded with `DIESCOPE_CUPTI_RECORD_HW_BUFFER_MB=1` and a drain every four
seconds.

Re-record after a driver or CUDA update. If a replay test then fails, the driver's behavior
changed.
