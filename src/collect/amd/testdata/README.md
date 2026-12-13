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
| `rocprof-abi.txt` | `gcc -I/opt/rocm/include -D__HIP_PLATFORM_AMD__ src/collect/amd/testdata/rocprof-abi-probe.c -o abi && ./abi`, (the probe source of commit bb2eee76) over the installed ROCm 7.2.4 headers (rocprofiler-sdk 1.1.0) |

The raw capture, with the AMD tools' printouts and both run folders, is kept outside this
repository, in the results repository at `amd/mi300x/2026-12-08/`. The tests that check the run's
numbers read its `samples.csv` and `gpu_util.csv` from the folder `DIESCOPE_AMD_RUN_DIR` names, and
skip when it is unset.

## Not captured

| Fixture | Reason |
|---|---|
| `amdsmi-copy-acc.csv` | needs a copy workload and amd-smi's accumulator; neither ran |
| `rocprof-abi-1.1.0-headers.txt`, `rocprof-abi-1.4.1.txt` | printouts made on other machines, not on this box |
| `amdsmi-fma-start.csv` | amd-smi's poll stream was captured as a text table, not as a CSV |
