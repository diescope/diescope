# Calibration

## Overview

Check an NVIDIA GPU's chip counters with `diescope calibrate` against work
Diescope counts itself, and write the result to a calibration record. `diescope
run` looks for a record that fits the GPU it measured and says in one note, and
in `report.json`, whether that GPU's counters are validated, partial or
unvalidated. The scenarios below are the command's behavior docs.

## User stories

- *"Can I trust this GPU's counters?"* `diescope calibrate`, then
  `diescope run --report out -- ./train` and read the calibration note.
- *"Why does my report say unvalidated?"* Read the note and the `calibration`
  block in `report.json`.

## Scope

- In this repository: `diescope calibrate` on an NVIDIA GPU, the record it
  writes, and the label `run` derives from it.
- Out of scope: GPUs other than NVIDIA, and live hardware in CI.

## Design

Exact values, notes and messages live in the feature files; each point names
the file that holds them.

- Judge each unit against the verdict rules in
  [01_command.feature](01_command.feature).
- Judge a unit inconclusive where the coverage scenarios in
  [01_command.feature](01_command.feature) say so.
- List a unit with no workload as not calibrated, as
  [01_command.feature](01_command.feature) defines.
- Treat `--quick` as no calibration, as
  [01_command.feature](01_command.feature) defines.
- Write the record where, and in the form, [02_record.feature](02_record.feature)
  defines.
- Write the record whole or not at all, as
  [02_record.feature](02_record.feature) defines.
- Choose the record `run` reads, and pass over the files it must not, as
  [03_label.feature](03_label.feature) defines.
- Derive the label and the note from the record as
  [03_label.feature](03_label.feature) defines.
- Write the `calibration` block of `report.json` as
  [03_label.feature](03_label.feature) defines.
- Refuse the GPUs and setups, and the arguments, in
  [04_refusals.feature](04_refusals.feature).
- On the fake device, judge a recording in place of launching kernels, as the
  header of [01_command.feature](01_command.feature) defines.

## Rollout

- [01_command.feature](01_command.feature): the verdicts per unit, coverage,
  units with no workload, and `--quick`.
- [02_record.feature](02_record.feature): where the record goes, what it names
  and holds, and how it is written.
- [03_label.feature](03_label.feature): the label, the note, which record fits,
  and the `report.json` block.
- [04_refusals.feature](04_refusals.feature): what `calibrate` refuses and its
  usage errors.
