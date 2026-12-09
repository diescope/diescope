# Apple fixtures

Raw output of Instruments' GPU Counters capture, of IOReport, and of `diescope run --counters xctrace`,
captured on two Apple Silicon Macs on 2026-12-08 and 2026-12-09 (UTC) with the public commit
`bb2eee76138e0bfeb25240319d13c3208b34ca9e` (diescope 0.5.0, built with `cargo build --locked --release`).
Rows are cut from the captures; no value inside a kept row or record is changed.

| Machine | Chip | OS | Tools | Captured (UTC) |
|---|---|---|---|---|
| M1 Ultra | Apple M1 Ultra, 48-core GPU, 20 CPU cores (16 performance, 4 efficiency) | macOS 27.2.1 (26B131) | Xcode 27.2 (27B52), xctrace 27.2 (27B52), cargo 1.99.0 | 2026-12-08, 22:37 to 23:01 |
| M4 Max | Apple M4 Max, 40-core GPU, 16 CPU cores (12 performance, 4 efficiency) | macOS 27.2.1 (26B131) | Xcode 27.2 (27B52), xctrace 27.2 (27B52), cargo 1.99.0 | 2026-12-09, 00:11 to 00:17 |

Each machine had one console session and no `xctrace` process running before any capture. Other apps were
open on the M1 Ultra (Ollama and LM Studio, idle). The CPU (`top -l 1`) read 68.7% to 89.1% idle on the M1 Ultra
before its captures and 93.6% idle on the M4 Max before its first; no GPU utilization was read.

Workload: `load`, a Metal program built with `swiftc -O -o load src/collect/apple/load.swift` at the
commit above. `load fma SECONDS [DUTY]` runs FP32 fused multiply-add chains, `load copy SECONDS [DUTY]`
copies buffers, and `load step SECONDS PERIOD` steps from idle to busy; DUTY 1 is full duty.
Every capture ran from the build folder with relative output paths, so no trace records a home path.

Counter exports come from
`xcrun xctrace export --input <capture>/capture.trace --xpath '/trace-toc/run[@number="1"]/data/table[@schema="<table>"]'`
with `gpu-counter-info` or `gpu-counter-value` as the table.

## Fixtures

| File | Lines | Capture command and source |
|---|---|---|
| `m1ultra_counter_info.xml` | 20 | The whole `gpu-counter-info` export of capture K1, 17 counters, 8,679 bytes. K1: `diescope run --counters xctrace --capture-s 1 --keep-capture K1 -- ./load fma 30 1`, M1 Ultra, 22:39 UTC. |
| `m1ultra_store_values.xml` | 1,635 | The first 1,632 rows of K1's `gpu-counter-value` export (2,374,101 rows). Every row is whole: the cut ends where all 17 counters' samples hold all 8 rings. |
| `m1ultra_store.trace/` | binary | K1's `capture.trace` bundle reduced to what the store reader opens: the stores of the `gpu-counter-value` (`indexed-store-54`), `time-info` (`-112`) and `gpu-counter-info` (`-116`, `-117`) tables, each with its `schema.xml` and `bulkstore`, and `corespace/run1/core/uniquing/strings`. The value store holds the same 1,632 rows as `m1ultra_store_values.xml`: its 4,096-byte header and each row's 44 bytes are unchanged and the rest of the rows are dropped. The files are zlib streams as Instruments wrote them, except the value store, recompressed after the cut. |
| `m1ultra_window_bins.csv` | 256 | K2's `counters.csv` (K2: `diescope run --counters xctrace --capture-s 20 --keep-capture K2 --report R2 -- ./load fma 30 1`, M1 Ultra, 22:39 UTC), the first 3 bins and the last 12 of its 202, all 17 counters each. The bins show the run's edge (`outside_run`), kept bins, two `partial_rows` bins and the closing `outside_run` bin. |
| `counters.tracetemplate` | binary | The counters template `diescope run` handed to xctrace for capture K1 (M1 Ultra), a binary keyed-archive property list, 40,367 bytes. K2's is identical. Not trimmed: cutting objects from a keyed archive breaks its object references. Its 19 instrument identifiers (UUIDs) are replaced by `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxNN` tokens of the same length, the same identifier by the same token, so the archive's relationships and offsets are unchanged. |
| `m4max_counter_info.xml` | 87 | The whole `gpu-counter-info` export of capture K3, 84 counters, 46,009 bytes. K3: `diescope run --counters xctrace --capture-s 10 --keep-capture K3 --report R3 -- ./load fma 20 1`, M4 Max. |
| `m4max_limiter_values.xml` | 1,003 | The first 1,000 rows of capture K4's `gpu-counter-value` export (10,759,486 rows). K4: `diescope run --counters xctrace --capture-s 3 --keep-capture K4 -- ./load fma 13 1`, M4 Max. Every counter has one ring, so each row is one whole sample. The rows are bin 1 (70 counters, none of ids 70 to 83) and the start of bin 9, at a 100 ms bin. The table the rows read against is K3's: both captures list the same 84 counters. |
| `m4max_load_bins.csv` | 201 | K3's `counters.csv`, rows of `F32 Utilization` (id 14) and `GPU Bandwidth` (id 76) only, all 100 bins. |
| `m4max_window_bins.csv` | 589 | `counters.csv` of `diescope run --counters xctrace --capture-s 6 --capture-at 4 --report R5 -- ./load fma 16 1`, M4 Max. Bins 4 to 7 and the last 3 of its 66, all 84 counters each: two `outside_run` bins, kept bins, and the closing `partial_rows` bin. |
| `m4max_copy_full_bins.csv`, `m4max_copy_half_bins.csv` | 101 each | `counters.csv`, ids 14 and 76 only, all 50 bins, of `diescope run --counters xctrace --capture-s 5 --report R6 -- ./load copy 16 1` and `... --report R7 -- ./load copy 16 0.5` (half duty), M4 Max. |
| `m4max_copy_full_powered.csv`, `m4max_copy_half_powered.csv` | 48 each | `samples.csv` of R6 and R7 whole: one row per kept bin, `gpu_powered_pct` the last column. |
| `m4max_step_counters.csv` | 48 | `counters.csv` of `diescope run --counters xctrace --capture-s 10 --report R8 -- ./load step 20 5.5`, M4 Max, rows of `F32 Utilization` only, all 47 bins. |
| `m4max_dcs_copy.csv` | 22 | `./ioreport_dcs 100 20 > dcs_copy.stdout`, started 3 s after `./load copy 16 1` began, M4 Max, whole. The tool is `src/collect/apple/testdata/ioreport_dcs.c` of the commit above, built with `clang -O2 -fblocks -o ioreport_dcs ioreport_dcs.c -framework CoreFoundation -lIOReport`. It reads IOReport's `PMP` / `DCS BW` / `AMCC RD+WR`. Columns: `dt_ns`, then the samples counted in each 32 GB/s bin; headers as recorded, padded with spaces. |

The `counters.csv` fixtures keep that file's columns:
`t_start_s,t_end_s,counter_id,counter_name,samples,incomplete_samples,mean,kept,reason,rows`.
Its rows are the build's own: `kept` and `reason` say what that build did with each bin.
`m1ultra_window_bins.csv` and `m4max_window_bins.csv` keep every counter of the bins they hold.
Files over 1,000 lines: `m1ultra_store_values.xml` (1,632 value rows, the least the store comparison
needs: one bin of 12 samples at 8 rings for each of 17 counters) and `m4max_limiter_values.xml`
(1,000 rows, bin 1 and the first samples of bin 9).

## Scrubbed

- `m1ultra_store.trace/.../uniquing/strings` held eight UUIDs in media-thread names (`<uuid>-mediaThread`, inflated lines 3253 to 3262). Each is replaced by `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxNN-mediaThread` (NN from 01 to 08), the same length, so every string keeps its index. The file is recompressed.
- `counters.tracetemplate`: the 19 UUIDs described above.
- Nothing else was replaced in any fixture. `K1/capture.trace/form.template`, which lists the owner's running process paths, was scrubbed on the Mac and is not part of the fixtures. The trace bundles of K3 and K4 and the 20 s bundle of K2 are not fixtures.
- The privacy scan (machine nicknames, user name, home-folder prefix, host names, UUIDs) inflates every compressed payload (the store files and the strings table, which are zlib streams) and reads the property list's strings before it looks for a match; it finds nothing in this folder.

## Not captured

| Fixture | Reason |
|---|---|
| `m1ultra_counter_values.xml` | its source is a bounded export from K2's 20 s bundle, which stays on the M1 Ultra |
| `m1ultra_fma.csv` | the probe that wrote it, `ioreport_raw.c`, is not in the repository |
| `m1ultra_sat_bins.csv` | needs an F16 or mixed kernel, which `load` does not have |
| `m1ultra_reused_values.xml` | came from a timing accident that cannot be made to happen again |
| `m4max_dcs_idle.csv` | no idle captures were taken on the M4 Max; the DCS run was taken under load |
| idle-GPU xctrace captures (M1 Ultra) | no counter rows on an idle GPU with this Xcode (`-- sleep 3` and `-- sleep 15`) |
| `m4max_generate_bins.csv`, `m4max_dcs_generate.csv`, `m4max_generate/` | need `llama-bench` and a model, which are not in the repository |
| `m4max27_energy_channels.txt`, `m4max27_energy_deltas.txt` | need `energy_delta` and the channel list writer, which are not in the repository |
| `m4max_dcs_synthetic.csv` | hand-built counts, not a recording |
| `m4max_copy/`, calibrate captures | out of scope |
| whole-run report folders (`m1ultra_full/`, `m4max_full/`) | out of scope; whole runs go to `diescope/results` after the release |
| `ioreport_gpuph.c` | a probe source, not output |
