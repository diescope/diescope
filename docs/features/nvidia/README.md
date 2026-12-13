# NVIDIA sampler

## Overview

The rules the NVIDIA chip-counter sampler applies to each sample before `run` writes
it. [counters.rs](../../../src/collect/nvidia/counters.rs) is the reference: its guard
drops or discards samples and counts them for the report's notes.

## User stories

- *"Why did a unit that idles near zero cost me samples?"* A reading a hair below
  zero is clamped to 0 and its sample is kept; see
  [01_sample_floor.feature](01_sample_floor.feature).
- *"What does the discard note mean?"* It names both bounds; see the note scenario in
  [01_sample_floor.feature](01_sample_floor.feature).

## Scope

- In this repository: the guard's floor and ceiling on the unit values of a chip
  sample, and the note it writes.
- Out of scope: the drain-boundary drop, every other sampler rule, and AMD and Apple
  samplers.

## Design

- Clamp a unit reading in the floor band to 0 and keep the sample, as the clamp
  scenarios in [01_sample_floor.feature](01_sample_floor.feature) define.
- Discard the whole sample for a unit reading outside the band, as the discard
  scenarios in [01_sample_floor.feature](01_sample_floor.feature) define.
- Change no other value of a kept sample.
- Add no flag to `run`.

## Rollout

- [01_sample_floor.feature](01_sample_floor.feature): the band that is clamped, the
  readings that discard a sample, and the discard note.

- [02_gb100_table.feature](02_gb100_table.feature): the chips and compute capabilities
  that select the `Blackwell GB100` table, and its one-pass fit.

## Recordings

None. The scenarios feed the guard rows in the GB205 layout; the values are stated by
the rule, not measured.

## Open questions

None.

## Related files

- The guard: [counters.rs](../../../src/collect/nvidia/counters.rs)
- The report folder: [result_sharing](../result_sharing/README.md)
