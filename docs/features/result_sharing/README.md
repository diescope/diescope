# Result sharing

## Overview

People pass Diescope results on. They attach a report folder to an issue, send
it to a colleague, or copy a `diescope view` page off a GPU machine. A report
folder holds what `view` needs to draw the run. Of each path in the command, it
keeps only the last part.

## User stories

- *"Here's the run that's slow."* `diescope run --report out -- <command>`,
  then attach the four files in `out` to the issue.
- *"Does this name me?"* Not through folders: each argument with a path in it
  keeps only the path's last part. A path that ends at your home folder ends at your
  user name, and arguments without a `/` are written as typed.

## Scope

- In this repository: what `run --report` writes. Viewing results is
  [local_view](../local_view/).
- Out of scope: `bench`, and publishing suite results to a public site
  (`share`, `verify`, the results repository). Each gets its own spec, written
  against `run`, before it's built.

## Design

- **The report folder.** `run --report DIR` writes four files into DIR and
  nothing else:
  - `report.json`, schema 1: what ran, on what, and the run's results at full
    precision, with its method number and calibration block.
    [report.rs](../../../src/run/report.rs) is its reference. It
    records no host name, serial number or UUID.
    The schema number changes when a field's name or meaning does
    (`src/run/report.rs`, the `SCHEMA` doc comment). A new `recipe` shape, a
    `null` recipe, or a different `meaning` string for one unit is not a schema
    change, so readers parse `recipe` as an opaque object or `null`.
    `measurement.chip_counters` is `true` when the source read chip counters
    and `false` when it did not. It is absent in reports written before the key;
    those read chip counters. A present value that is not a boolean is an error
    that names the key; `view` and `chart.csv` take a run to be
    counterless from it, not from the notes.
  - `samples.csv`: one row per usable chip sample, cut to the run.
  - `gpu_util.csv`: one row per usable GPU-Util span, cut to the run, with the
    columns `t_start_s`, `t_end_s`, `gpu_util_pct` and `source`. `source` is
    the span's origin as `report.json`'s `measurement.gpu_util_source` names
    it: `nvml-samples` or `nvml-polls` on a GPU.
  - `chart.csv`: the bins `diescope view` draws, one row per bin, with the
    columns `t_start_s`, `t_end_s`, `gpu_util_pct` and `die_util_pct`. A value
    is empty when its bin has none.
  - Times in every CSV are seconds from the run's start. Every other value is
    a finite number or empty.
  - `report.json` is written last, so a folder that holds it holds the other
    three.
- **No folders.** In `report.json`'s `command`, an argument with a `/` in it
  keeps only what follows its last `/`, marked `…/`: `/home/ana/models/q.gguf`
  and `--model=/home/ana/q.gguf` are both written `…/q.gguf`, `/data/runs/out/`
  is written `…/out`, and the script in `sh -c 'sleep 2 && ./burn fma 4'` is
  written `…/burn fma 4`. A path that ends at a folder keeps that folder's
  name, so `/home/ana` is written `…/ana`. No other field holds a path. What
  `run` prints to the terminal keeps the folders.

## Rollout

One pull request at a time, each leaving every command working. Each pull
request's scenarios are its bar.

1. **The report folder**, with `gpu_util.csv` and no folders in the command:
   [01_report_folder.feature](01_report_folder.feature), its `@gpu` scenario
   run by a person on an NVIDIA GPU.
2. **`diescope view`** for the report folders named.
3. **Finding and opening runs.**

Steps 2 and 3 are [local_view's](../local_view/README.md#rollout).

## Related files

- GPU-Util over the run: [metrics.rs](../../../src/metrics.rs)
- The earlier spec of `share`, `verify` and the results repository, as
  reference: `git show 0fdbd50b:docs/features/result_sharing/`
