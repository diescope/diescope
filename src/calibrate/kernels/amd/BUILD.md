# The gfx942 code object

`calibrate.co` holds the five calibrate kernels for AMD Instinct MI300X (gfx942), one
code object the binary embeds (`kernels/amd.rs:OBJECT`). Its sources are `calibrate.hip`,
which includes `stamp.hip` and one file per workload (`matrix.hip`, `vector.hip`,
`lds.hip`, `l2.hip`, `hbm.hip`).

## Build

On a machine with `hip-runtime-amd`:

```sh
export PATH=/opt/rocm/bin:$PATH
hipcc --genco -O3 --offload-arch=gfx942 -o calibrate.bundle calibrate.hip
clang-offload-bundler --unbundle --type=o \
  --targets=hip-amdgcn-amd-amdhsa--gfx942 --input=calibrate.bundle --output=calibrate.co
```

`hipcc --genco` writes a clang offload bundle; the unbundled gfx942 ELF is the committed
file. The compile printed no warnings. The bundle (`calibrate.bundle`, sha256
`9c32a7a4002a14f8a9f49eb642b3340f298d04826e430db313f377c37ad7b04e`) is the fallback if
the runtime does not take the bare ELF: no run has loaded either on a GPU.

Built with: HIP 7.16.0, AMD clang 24.0.0git (bdc35841c97ff51400273b91d7bc05c96e19c2d9),
Arch packages hip-runtime-amd 10.1-2, rocm-core 10.2-1, rocm-llvm 2:10.2-1,
comgr 2:10.2-1. The ELF's sha256 is
`c305357046cb88ca55ef245f7915f740a6faa04392be2d3dbb2645b60f77e187`. Its header names
`EM_AMDGPU`, flags `0x54c` (gfx942 with xnack and sramecc), and `amdhsa.target`
`amdgpu9.42-amd-amdhsa-unknown-gfx942`. Its kernels are `matrix_mfma`, `lds_read`,
`vector_fma`, `hbm_copy` and `l2_read`.

## What the code does

- The loader reads the target from the ELF header (`loader.rs:object_target`) and
  refuses a device of another target or a HIP runtime below major 7 before
  `hipModuleLoadData` (`loader.rs:check`, `loader.rs:load_object`). The refusal names
  the object's target, the device's and the runtime's version. It selects the checked
  device with `hipSetDevice` just before the load (`loader.rs:Runtime::select`) and
  loads only the embedded object.
- The device's target is found in the bytes of its properties struct
  (`loader.rs:device_target`), read into an 8-aligned buffer larger than the
  1472-byte `hipDeviceProp_tR0600` (`loader.rs:Props`).
- Every kernel takes `out`, `src`, `dst`, `vecs` (`unsigned`), `iters` (`int`), `stamps`, as `kernels/amd.rs:Args` holds them (`Args::new` and `AmdWorkload::work` refuse a count wider than those), and each workgroup
  writes five words of stamps: cycles, `s_memrealtime` ticks, its place, its earliest
  start and latest end (`stamp.hip:stamp_end`).
- The stamps' ticks are of a 100 MHz clock, so a tick is 10 ns
  (`rig/finish.rs:StampClock::decode`).
- The work a pass counts is per workload (`kernels/amd.rs:AMD_WORKLOADS`): Matrix and
  Vector in FLOPs, L2, LDS and HBM in bytes. A test holds each constant to its
  `.hip` source (`tests.rs:the_constants_match_the_kernel_sources`).
- Nothing launches the kernels yet; the `.hip` files compile and the loader's refusals
  are tested, and no run has loaded the object on a GPU.
