# AMD fixtures

Raw output of the AMD tools and of `diescope run` on one AMD Instinct MI300X, captured on
2026-12-08 (UTC, 23:26 to 23:30) with the public commit
`bb2eee76138e0bfeb25240319d13c3208b34ca9e` (diescope 0.5.0, built with `cargo build --release`).

Box: one cloud virtual machine, two visible GPUs (both `AMD Instinct MI300X VF`, gfx942),
Intel Xeon Platinum 8470 (26 vCPU), 440 GiB memory, Ubuntu 24.04.4 LTS, kernel 6.8.0-124-generic.
Versions: ROCm 7.2.4, amd-smi tool 26.2.2+97f5574fe2 and library 26.2.2, amdgpu driver 6.16.13,
rocprofiler-sdk 1.1.0 (`rocprofv3 --version`, git 97f5574fe2fdc7bef44fb01545347912ee9f1779).
The captures use GPU 0, the default of `diescope run`. The box was idle apart from the workload.

Workload for the run captures: a dependent FP32 FMA kernel (304 x 4 blocks of 256 threads,
20000 iterations each) launched repeatedly for 8 s, built with
`/opt/rocm/bin/hipcc -O3 --offload-arch=gfx942`.

## Fixtures

| File | Command |
|---|---|
| `amd-smi-version.txt` | `amd-smi version` |
| `amd-smi-static.txt` | `amd-smi static -g all` |
| `amd-smi-metric-snapshot.txt` | `amd-smi metric -g 0 -u -p -t` (one read, no load) |
| `amdsmi-monitor-run1.txt`, `amdsmi-monitor-run2.txt` | `amd-smi monitor -u -m -p -t -g 0`, 12 s timeout, during the workload; one header and one row each |
| `rocm-smi-productname.txt` | `rocm-smi --showproductname` |
| `rocm-version.txt` | `cat /opt/rocm/.info/version` |
| `rocprofv3-version.txt` | `rocprofv3 --version` |
| `rocprof-abi.txt` | `gcc -I/opt/rocm/include -D__HIP_PLATFORM_AMD__ src/collect/amd/testdata/rocprof-abi-probe.c -o abi && ./abi`, (the probe source of commit bb2eee76) over the installed ROCm 7.2.4 headers (rocprofiler-sdk 1.1.0) |
| `locked-run1/`, `locked-run2/` | `sudo -E ./target/release/diescope run --report <dir> -- ./work fma 8`: `samples.csv` and `gpu_util.csv` of each run |

The two runs held SYS_PERFMON (run under `sudo -E`), so rocprofiler's counters were open: CU busy
and the instruction counters read non-zero (Vector 61.0%, CU busy 91.3% in both runs). A run
without SYS_PERFMON reads 0% on every counter unit; those runs are not fixtures.
From each run folder only `samples.csv` and `gpu_util.csv` are kept; no `report.json` or
`chart.csv`.

## Scrubbed

Serial and unique-id fields are replaced: `ASIC_SERIAL` by `<serial>` in `amd-smi-static.txt`,
the GPU `GUID` values by `<guid>` in `rocm-smi-productname.txt`. The `$ command` and `exit=` lines
in the version files are the capture script's own wrapper lines. Nothing was cut from any file.

## Not captured

| Fixture | Reason |
|---|---|
| `amdsmi-copy-acc.csv` | needs a copy workload and amd-smi's accumulator; neither ran |
| `calib-*.csv` | calibrate is out of scope; no calibration ran |
| `rocprof-abi-1.1.0-headers.txt`, `rocprof-abi-1.4.1.txt` | printouts made on other machines, not on this box |
| `amdsmi-fma-start.csv` | amd-smi's poll stream was captured as a text table (`amdsmi-monitor-run*.txt`), not as a CSV |
