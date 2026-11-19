# Local view

## Overview

`diescope view` renders runs as one self-contained HTML page and opens it in
the browser, or prints its path on a machine with no display. It takes report
folders, and folders that hold them, and puts every run it finds on one page,
each labeled by its path.

## User stories

- *"How did that run go?"* `run --report` ends by printing the `view` command.
  On a desktop the page opens.
- *"Which of my eight nodes is slow?"* Run the same command with `--report` on
  each node, `rsync` each report folder into `fleet/<node>/`, then
  `diescope view fleet --out fleet.html`, then copy the one file to a laptop.
  Each run is labeled by its path, so the node names the person chose tell the
  machines apart.
- *"I just want to compare two runs."* `diescope view a b` puts both on one
  page.

## Scope

- In this repository: `view`, and the line `run --report` prints after the
  report's path.
- `view` makes no network connection and needs no GPU.
- Out of scope: a local server, and an index of past runs kept by Diescope (a
  folder of report folders passed to `view` is one).

## Design

- **One file.** The page inlines its styles and charts and loads nothing.
- **What a run shows.** Each run's section is headed by its label. When the
  command didn't exit 0, a status line under the label says how it ended, as
  `report.json` records it: `Exit code N`, `Killed by signal N`, or
  `Stopped by signal N` when a signal stopped the run. Then it shows the
  command, `run`'s first line (how long the run took, on what GPU, and whether
  its result is partial), and the numbers `run` prints at the end (GPU-Util,
  DIE-Util and its limiting unit, Compute, Memory, Engines and the utilization
  gap), read from `report.json` and formatted as `run` formats them. Under the
  numbers are the notes `run` printed about how the run was measured, such as
  other work on the GPU, as it printed them.
- **The chart.** Under the numbers is a chart of GPU-Util and DIE-Util over the
  run, drawn from `samples.csv` and `gpu_util.csv`. Each bin's DIE-Util and
  GPU-Util are worked out as `run` works out the run's, over the chip samples
  in that bin. Each bin is drawn flat across its width, a line breaks where a
  bin has no value, each line is named at its end, and time ticks fall on
  round seconds.
- **Runs are untrusted.**
  - The page runs no script and escapes every value it shows, `'` included, in
    the one function that writes HTML, charts included. Bidirectional control
    characters are dropped.
  - The first element in `<head>` sets the Content-Security-Policy
    `default-src 'none'; style-src 'unsafe-inline'; form-action 'none';
    base-uri 'none'`.
  - From a report folder `view` reads `report.json`, `samples.csv` and
    `gpu_util.csv`, each a regular file of any size and not a link, and
    nothing else. It reads every value in the CSVs but `source` as a finite
    number or empty, and clips every time to the run.
  - The names it prints to the terminal are printable ASCII.
- **Inputs are read-only.** The page goes to `--out`, or by default to
  `diescope/view/index.html` in the user's cache folder (`$XDG_CACHE_HOME`,
  else `~/.cache`, each only when it's an absolute path). It's written by
  rename, which replaces a link at that path instead of following it. `view`
  never writes into the folders it reads.
- **Opening it.** `view` prints the page's path. On a desktop it also hands the
  page to `xdg-open`: when `DISPLAY` or `WAYLAND_DISPLAY` is set and
  `SSH_CONNECTION` isn't. Scenarios run with no display unless they set one.
- **Finding runs.** `view` walks the folders it is given and follows no
  symlink.
  - A folder with `report.json` is a report folder, and the walk doesn't look
    inside it.
  - Every other file is skipped while walking, and an error when named
    directly.
  - A report folder `view` can't read, or a folder below the one named that it
    can't open, is skipped with a warning while walking. Named directly, a
    report folder it can't read is an error.
  - Runs appear in the order their paths were given, and by path within a
    folder, comparing names byte by byte.
- **Getting there.** `run --report DIR` prints `View: diescope view DIR` on the
  line after the report's path, with DIR quoted for the shell when it needs it,
  and `./` before a DIR that starts with `-`.
- **Labels are paths.** A run is labeled by its path from the folder named,
  under that folder's own name, so no folder above it reaches the page:
  `diescope view ~/fleet` labels a run `fleet/node1/run`, and so does
  `diescope view .` run inside `fleet`.

## Rollout

Steps 2 and 3 of [result_sharing's rollout](../result_sharing/README.md#rollout),
one pull request each:

2. [01_one_run.feature](01_one_run.feature): the page for the report folders
   named, written to `--out`.
3. [02_finding_runs.feature](02_finding_runs.feature): walking folders,
   labels, the default page path, the opener, and the line `run` prints.

## Related files

- The record: [report.rs](../../../src/run/report.rs)
- How `run` formats its numbers: [render.rs](../../../src/run/render.rs)
- GPU-Util over the time chip samples cover: [metrics.rs](../../../src/metrics.rs)
