# Setup

`diescope setup` prints what this machine's GPUs need for `diescope run` to read their
counters, one section per vendor whose driver is present, each failing check with its fix.
[setup.rs](../../../src/setup.rs) is the reference.

- Which sections print: [01_vendor.feature](01_vendor.feature). The AMD checks:
  [02_amd.feature](02_amd.feature). The Apple chip data fetch:
  [03_apple.feature](03_apple.feature), in `src/setup/apple.rs`.
- Setup writes nothing but the chip data file in the cache folder, and only on a Mac.
- A failed fetch is a note: setup exits 0 when every check passes, whatever the notes say.
