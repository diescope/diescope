# Apple silicon

## Overview

Support `diescope run` on Apple silicon with and without xctrace. Follow the
report and capture scenarios linked below.

## User stories

- *"How busy was my Mac's GPU?"* `diescope run --report out -- <command>`.
- *"How close did it come to its peak?"*
  `diescope run --counters xctrace --capture-s 5 --report out -- <command>`. The capture covers only its window, so on a run longer
  than the window the chip coverage is partial by construction.

## Scope

- In this repository: `diescope run` on a Mac in both shapes, and the report
  folder it writes. `diescope view` reads that folder as it reads any other
  ([local_view](../local_view/)).
- `diescope calibrate` on a Mac: the known-load check and its record
  ([05_known_load_check.feature](05_known_load_check.feature)).
- `diescope setup`'s Mac lines: [setup](../setup/).
- Out of scope: any chip-counter source on a Mac
  other than `xctrace`.

## Design

Exact values, notes and messages live in the feature files; each point names
the file that holds them.

### Without xctrace

- Read GPU-Util as the IOReport scenarios specify.
  [01_run_without_xctrace.feature](01_run_without_xctrace.feature)
- Write the GPU's identity and the empty fields as the report scenarios
  specify. [01_run_without_xctrace.feature](01_run_without_xctrace.feature)
- Refuse a run as the error scenarios specify.
  [04_errors.feature](04_errors.feature)

### With xctrace

- Accept and refuse the capture flags as their scenarios specify.
  [02_run_with_xctrace.feature](02_run_with_xctrace.feature),
  [04_errors.feature](04_errors.feature)
- Probe and cache the counter profile as the probe scenarios specify.
  [04_errors.feature](04_errors.feature)
- Keep and leave out bins as the bin scenarios specify.
  [02_run_with_xctrace.feature](02_run_with_xctrace.feature)
- Choose units, diagnostics and keys as the chip scenarios specify.
  [03_units_by_chip.feature](03_units_by_chip.feature)
- Write the notes as the note scenarios specify.
  [02_run_with_xctrace.feature](02_run_with_xctrace.feature)
- Keep a failed capture's records as the failure scenarios specify. Delete
  those folders once you no longer need them.
  [02_run_with_xctrace.feature](02_run_with_xctrace.feature)

### The known-load check

- Run the FP32 load, the step, the idle level, half duty and the copy loads, judge
  each and write the record as the scenarios specify.
  [05_known_load_check.feature](05_known_load_check.feature)

## Rollout

1. [01_run_without_xctrace.feature](01_run_without_xctrace.feature): GPU-Util
   from IOReport, the values a Mac writes into schema 1, and the CSVs, with a
   `macos-latest` CI job.
2. [02_run_with_xctrace.feature](02_run_with_xctrace.feature): the capture,
   its bins, its notes, stops and kept traces.
3. [03_units_by_chip.feature](03_units_by_chip.feature): the compute and
   memory units for each chip, their meanings and notes, and every
   diagnostic's name, key, recipe and definition.
4. [04_errors.feature](04_errors.feature): the capture flags' limits, missing
   tools, and the runs that write no report. Each scenario ships with the step
   whose flag or reading it names.

5. [05_known_load_check.feature](05_known_load_check.feature): `diescope
   calibrate` on a Mac, its verdicts and the record `run` reads.

The `@gpu` scenarios need a Mac with Apple silicon, and full Xcode where they
name it. Those about the Mac itself (no Xcode, no root, a missing tool, a kept
or failed trace) have no recorded twin: what they check is the machine.

## Catalog keys

- Added by the Apple PR: `fp32_fp16` and `external_memory`, with their
  `meaning` text. main's catalog lacks them, so main writes their `meaning` as
  `null` today. [03_units_by_chip.feature](03_units_by_chip.feature)

## Chip data

Apple's published memory bandwidth per chip is data, not code
([chips.json](../../../src/collect/apple/chips.json), read by
[peaks.rs](../../../src/collect/peaks.rs)). The file holds integer `schema` 1, a `version`,
an `fp16_checked` list and `rows`. A row has `chip` (as the Mac reports it), `cores` and
`memory_gb` (both keys required; `null` means every one), `gbs`, an apple.com `source` and a
`date`. Two rows that one machine could match with equal specificity are refused.

`run` reads `--peaks FILE` first, else the file `diescope setup` cached, if valid and not
older than the built-in copy, else the built-in copy, and never uses the network. A `--peaks`
file that is missing or invalid refuses the run before the command starts, with the path in
the error. A chip with no row has no External memory unit and one notes line that names the
fixes. A memory unit's note names the chip data's version, its origin (embedded, cache or
override) and the row's source and date.

## Open questions

- The `recipe` of the `FP32+FP16` and `External memory` units and of the
  `FP32+FP16 limiter` diagnostic: no value within schema 1 yet, pending the
  owner's decision.
- Proposed wording (`# Proposed` in the feature files): the capture notes in
  [02_run_with_xctrace.feature](02_run_with_xctrace.feature), the stop note,
  the two retained-records messages, the probe message, and the end of the probe error in
  [04_errors.feature](04_errors.feature); every unit note and six diagnostic
  definitions (with the `FP32` part) in
  [03_units_by_chip.feature](03_units_by_chip.feature).

## Related files

- The record: [report.rs](../../../src/run/report.rs)
- Unit keys and classes: [catalog.rs](../../../src/collect/catalog.rs)
- The report folder: [result_sharing](../result_sharing/README.md)
