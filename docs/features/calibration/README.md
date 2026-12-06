# Calibration

## Overview

`diescope calibrate` checks a GPU's chip counters against work whose size Diescope counts
itself and writes the result to a calibration record (`src/calibrate.rs`, module doc;
`src/calibrate/record.rs:build`). `diescope run` looks for a record that fits the GPU it
measured and says in one note, and in `report.json`'s `calibration` block, whether that
GPU's counters are validated, partial or unvalidated (`src/calibrate/lookup.rs:found`;
`src/run/finish.rs:measure`).

## What a report says

- The status is validated, partial or unvalidated (`src/calibrate/lookup.rs:describe`).
  - validated: a full record in which every unit of the report's table passed.
  - partial: a full record in which some units passed.
  - unvalidated: anything else, including no record, a quick record, or no pass.
- A validated label names the passing units with unconfirmed peaks, as `validated, L2 peak
  unconfirmed`. `calibration.label` holds that label, without the verdict groups or the
  record name (`src/calibrate/lookup.rs:describe`; `src/calibrate/record.rs:unconfirmed`).
- L1 stays out of the label: a record that has no L1 verdict is judged on the other units,
  and L1 is not named in the note (`src/calibrate/lookup.rs:describe`, the `l1` filter). A
  record written before L1 had a calibration therefore reads `validated` when every other
  unit passed.
- The note reads `Calibration: <label>; pass: ...; fail: ...; inconclusive: ...; not
  calibrated: ...; record: <file>`, with `, quick` after the file for a quick record. A
  verdict group with no unit is left out. With no record it reads `Calibration:
  unvalidated; record: none for this GPU, driver and unit table`
  (`src/calibrate/lookup.rs:describe`, `NONE`).
- `run` adds the note to the run's notes, so it reaches stderr, `report.json`'s `notes` and
  the `diescope view` page without a change to any of them (`src/run/finish.rs:measure`;
  `src/view.rs:notes`).
- `report.json` is schema 2 and carries `method` and a `calibration` block
  (`src/run/report.rs:SCHEMA`, `report_json`):
  - `method`: the method number of this Diescope's measurement, `run::METHOD`, 1
    (`src/run/report.rs:METHOD`).
  - `calibration.label`: the label above (`src/calibrate/lookup.rs:describe`).
  - `calibration.record`: the record's file name, or null.
  - `calibration.method`: the `method` the record names, or null when there is no record or
    the record names none (`src/calibrate/lookup.rs:Found`).
- `diescope view` reads schema 2 only (`src/view.rs:record`).

## Which record fits

- `run` reads the regular `.json` files of at most 16 MB in the records folder. A symlink,
  a FIFO and a file without the `.json` extension are passed over
  (`src/calibrate/lookup.rs:label`, `read`, `MAX_FILE_BYTES`).
- A record fits when its `kind` is `calibration`, its schema is 7, and its GPU name, driver
  and unit table equal the report's. Each unit it checked must be read the report's way: the
  record's `recipe` equals the report's recipe for that unit key
  (`src/calibrate/lookup.rs:fits`).
- Among the records that fit, a full one wins over a quick one, then the newest by its
  `date` (`src/calibrate/lookup.rs:label`).
- The record's `method` is not matched; `run` reports it (`Found.method`).

## The record

- One file per GPU model, driver and unit table in `$XDG_DATA_HOME/diescope/calibrations`,
  or `~/.local/share/diescope/calibrations` when that is unset, or at `--out FILE`
  (`src/calibrate/record.rs:path`, `data_dir`). Without either variable and without
  `--out`, `calibrate` fails with "no folder for the record".
- It is written through a temporary file and renamed, so a reader never sees half of one
  (`src/calibrate/record.rs:write`).
- It holds `kind`, `schema` (7), `method`, `quick`, `date`, the Diescope version and
  commit, `gpu` (`name`, `driver`, `chip`, `unit_table`), the compute capability, SM count
  and one entry per unit of the table (`src/calibrate/record.rs:Record`, `build`).
- A unit entry holds `name`, `key`, `recipe`, `verdict` (`pass`, `fail`, `inconclusive` or
  `not_calibrated`), `ceiling_pct`, `peak_unconfirmed` (written only when true), `reasons`,
  `checks` and every load's numbers (`src/calibrate/record.rs:UnitEntry`).
- `recipe` is how the unit is read in `report.json`; the lookup matches each checked
  unit's `recipe` (`src/calibrate/lookup.rs:fits`).
- `calibrated_recipe` is written for L2 only. It names the counters the L2 verdict read:
  the sector count, its peak count and a scale. On GA100 and GH100 (compute 8.0 and 9.0)
  the judge reads the texture-sector counters, where every other chip reads the L2 sector
  counters, and on GA10x (compute 8.6) the reading is scaled by 0.5, because CUPTI's L2
  peak there is half of the others'. So the L2 counter the judge read on those chips
  differs from `run`'s recipe for L2. The lookup ignores `calibrated_recipe` and matches
  `recipe` alone (`src/calibrate/judge/l2.rs:calibrated_recipe`, `sector_counts`,
  `GA10X_PEAK_SCALE`; `src/calibrate/record.rs:UnitEntry`).
- An MI300X (gfx942) record names its unit table `gfx942` and has no compute capability; its
  five units (Matrix, Vector (FP32, int), L2, LDS, HBM) are judged by the rows
  `On::Table("gfx942")` in `src/calibrate/kernels.rs:MEASURED`. The Vector, LDS and HBM rows
  are set from three MI300X VF runs (ROCm 7.2.4, 2026-12-05); the Matrix and L2 rows are still
  starting values, and `set_by` on each row says which (`src/calibrate/kernels.rs:MEASURED`,
  `src/calibrate/judge/amd.rs:JUDGES`). On those runs Matrix read inconclusive because its
  block coverage at fewer CUs was under `MIN_COVERAGE` and L2 failed its ceiling, so the
  record reads partial (`src/calibrate/judge.rs:MIN_COVERAGE`,
  `src/calibrate/lookup.rs:describe`); `src/calibrate/testdata/mi300x_full.json` is one of
  those runs.

## Verdicts

- FP32 is inconclusive when its blocks ran for under 99% of the work window
  (`src/calibrate/judge.rs:MIN_COVERAGE`); FP32 and DRAM are inconclusive at a load whose
  counter window runs more than 0.1% longer than its work window
  (`src/calibrate/judge.rs:COVERAGE_SLACK`).
- DRAM has no coverage cutoff, and the peak each load implies must agree within 3% across
  loads at one memory clock (`src/calibrate/judge.rs:IMPLIED_PEAK_SPREAD`;
  `src/calibrate/judge/dram.rs`).
- A unit with no workload in the run gets `not_calibrated`, with the reason "calibrate has
  no workload for this unit" (`src/calibrate/record.rs:NO_WORKLOAD`).
- A record validates one state of one chip: its model, driver and unit table. A report on
  another driver reads unvalidated until `calibrate` runs on it
  (`src/calibrate/lookup.rs:fits`).

## What `calibrate` refuses

- A GPU other processes compute on, a datacenter GPU that reports no fan (`--allow-no-fan`
  turns the refusal into a warning), a GPU in a VM (`--allow-vm` likewise), and an
  architecture other than Ampere, Ada, Hopper and Blackwell
  (`src/calibrate/refuse.rs:decide`, `unit_table`).
- `calibrate` takes no command to run, and `--device N` names a GPU as `nvidia-smi` numbers
  them (`src/calibrate.rs`, usage text).
- `--quick` runs short loads, for checking the setup; a quick record is never a
  calibration (`src/calibrate/lookup.rs:describe`).

## Macs

`diescope calibrate` on a Mac is a known-load check: an FMA load that counts its own work,
run under `run --counters xctrace`, and, where the chip's table has External memory, two
copy loads (`src/collect/apple/calibrate.rs:check`; `src/calibrate.rs:mac_in`). A Mac
record names the Mac table, FP32 or FP32+FP16 and External memory, and each unit that
passes carries `peak_unconfirmed`, so the label reads
"validated, FP32, External memory peak unconfirmed" on an M4 Max, because the FP32 load
runs below the chip's peak and the memory peak is Apple's published figure
(`src/calibrate/record.rs:build_apple`). The record
says `establishes_peak: false`. The Mac has no row for the integer, cache, tensor or
load/store units that NVIDIA's table has: the Apple counters outside the compute unit and
External memory are diagnostics. FP32+FP16 needs a checked chip and family with both
counters, and External memory needs the chip and core count to have a `PEAKS` row, so a
chip without one has no memory unit and its record reads partial, with External memory not
calibrated (`src/collect/apple/units.rs:unit_for`, `peak_for`, `known_unit_names`;
`src/calibrate/lookup.rs:describe`). The Mac's own page is
[the Apple plan](../apple/README.md).

## Testing without a GPU

On the fake device (`DIESCOPE_TEST=fake-device`), `calibrate` judges a recording of a real
run's loads from `src/calibrate/testdata/` in place of launching kernels, named by
`DIESCOPE_CALIBRATE_RECORDING` (`src/calibrate.rs`, module doc;
`src/calibrate/testdata/README.md`). The fake device's GPU has no driver, so its record has
a null `gpu.driver` (`src/collect/fake.rs`, the identity's `driver: None`;
`src/calibrate.rs`, `GpuInfo`).

The scenarios are in [01_command.feature](01_command.feature),
[02_record.feature](02_record.feature), [03_label.feature](03_label.feature) and
[04_refusals.feature](04_refusals.feature).
