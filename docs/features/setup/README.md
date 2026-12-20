# Setup

## Overview

`diescope setup` prints what this machine's GPUs need for `diescope run` to read their
counters, one section per vendor whose driver is present, each failing check with its
fix. [setup.rs](../../../src/setup.rs) is the reference; each vendor's checks are in
`src/setup/nvidia.rs`, `amd.rs` and `apple.rs`.

## User stories

- *"What is missing on this machine?"* `diescope setup`, then run each `fix:` line.
- *"Is my MI300X or my Mac ready?"* The AMD and Apple sections list their checks in the
  order a run hits them.

## Scope

- In this repository: which sections print ([01_vendor.feature](01_vendor.feature)),
  the NVIDIA checks ([02_nvidia.feature](02_nvidia.feature)), the AMD checks
  ([03_amd.feature](03_amd.feature)), the Apple checks and the chip data fetch
  ([04_apple.feature](04_apple.feature)).
- Out of scope: running the Apple counter-profile probe, the `setcap cap_perfmon` fix
  for AMD, and live hardware in CI.

## Design

- Choose sections from the drivers present, not from the libraries `run` loads.
- Write nothing but the chip data file in the cache folder, and only on a Mac.
- Exit 0 when every check passes, whatever the notes say.
