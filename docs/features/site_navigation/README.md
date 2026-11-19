# Site navigation

## Overview

diescope.com lists every published run and lets a reader find one among thousands: by
GPU, by workload, or in the list of every run, which sorts, filters, searches and pages.
Each run opens on its own page, the page `diescope view` draws for it.

## User stories

- *"What's been run lately?"* Home lists the newest runs, then every GPU and the most-run
  workloads.
- *"How does my GPU do?"* `/hardware/nvidia-rtx-a5500` lists every run on that GPU, newest
  first.
- *"Which Ampere runs were limited by DRAM?"* Filter `/runs` by architecture and limiting
  unit.
- *"Has anyone run llama on an L4?"* Search `/runs` for "llama l4".
- *"What else has this contributor sent?"* Filter `/runs` by contributor.

## Scope

- In this repository: the site's pages that list runs, and the frame around a run's page.
- Out of scope: how a run gets published, the prose pages (Method, Install, Contribute),
  the palette, and lists inside local `view`.

## Design

- **Pages.**

  | Page | Address | Lists |
  |---|---|---|
  | Home | `/` | the 10 newest runs, every GPU, the 10 most-run workloads |
  | Runs | `/runs` | every run |
  | Hardware | `/hardware/<gpu>` | every run on one GPU model |
  | Workloads | `/workloads` | every workload |
  | Workload | `/workloads/<workload>` | every run of one command |
  | Run | `/r/<run>` | one run |

- **A workload is a command.** Runs whose `command` in `report.json` matches argument for
  argument share a workload, and its page is titled by that command.
- **Addresses.**
  - `<gpu>` is `gpu.name` in lowercase, with each run of characters other than letters
    and digits replaced by one `-`.
  - `<workload>` is the command's words in lowercase joined by `-`, cut to 40 characters
    with no `-` at the end, then `-` and the first 8 hex digits of the SHA-256 of the
    command's arguments, each followed by a NUL byte. A word is a run of letters and
    digits.
  - `<run>` is the first 12 hex digits of the SHA-256 of the run's `report.json`.
  - Publishing the same report folder again gives the same address, and adding runs
    changes no address.
- **Run lists.**
  - Columns: Date, GPU, Workload, Duration, GPU-Util, DIE-Util, Limiting unit. A hardware
    page drops GPU, and a workload page drops Workload. A run's notes are on its page.
  - Date is `created_unix_s` as a UTC date, `YYYY-MM-DD`. Duration and the percentages
    are formatted as `run` prints them.
  - A partial run, one whose counters covered less than 90% of it, shows "Partial"
    beside its DIE-Util.
  - A row opens its run. GPU and Workload cells open their pages.
  - Narrower than the columns, a run is two lines: its command and DIE-Util, then its
    date, GPU, duration, limiting unit and GPU-Util. The whole row opens the run, and a
    line of links sorts.
- **Order.** Newest first. Date, GPU, Workload and Duration sort either way; results
  don't. Equal values fall back to newest first, then to address.
- **Filters and search** (`/runs`). Filters for GPU, architecture, limiting unit and
  contributor offer only the values present, each with its count, and combine. Search
  matches runs whose GPU name or command holds every word typed as a whole word, ignoring
  case. Words split at anything but letters and digits.
- **Pages of 50.** A list's address holds its sort, filters, search and page number, so a
  copied link reopens the same list. Changing the sort, a filter or the search goes back
  to page 1.
- **The run page** is `view`'s page for the run, headed by its command and GPU, under the
  trail Diescope / GPU / workload. Its `report.json`, `samples.csv` and `gpu_util.csv`
  download from beside it.
- **Submitters.** A run is submitted by a GitHub login, or anonymously; publishing
  records which, and `report.json` never does. A run's page reads "Submitted by @login",
  and the login opens `https://github.com/<login>`. An anonymous run's page reads
  "Submitted anonymously", and nothing the site serves holds its login: no page, filter
  count or data file. Its pull request still names its author.
- **Runs are untrusted.** Every value from a report is escaped as `view` escapes it. Run
  pages run no script.
- **Test data.** Scenarios name these fixture sets:
  - `real`: 12 runs on an NVIDIA RTX A5500, as `diescope run --report` wrote them.
  - `synthetic`: 5,000 runs generated from the shapes of `real`, spread over more GPU
    models, each a `report.json` alone whose `diescope.version` is `0.0.0-synthetic`.
    Never published.

  Build them into the git-ignored `fixtures/` from the report folders in
  `fixtures/runs/`, which make up `real`:

  ```sh
  python3 scripts/site-fixtures.py fixtures/runs/*
  ```

  `real` is whatever folders are named. Built from other runs, its addresses, dates
  and numbers differ from the scenarios'. Runs like them come from
  [`tests/gpu/burn.cu`](../../../tests/gpu/burn.cu) on an NVIDIA GPU, one per mode:

  ```sh
  nvcc -O2 -std=c++17 -arch=native tests/gpu/burn.cu -o burn
  diescope run --report fixtures/runs/int -- ./burn int 4
  ```
- **Prototype.** [prototype/](prototype/) draws every page from the fixtures, with
  placeholder colors, and `#` before each address. Render the `view` pages, whose
  charts the run pages show, then serve `fixtures/serve`, which the generator links to
  the prototype and the fixtures and nothing else, and open `/` there. `?data=` picks `all`,
  one set, or `empty`.

  ```sh
  mkdir -p fixtures/view
  for d in fixtures/real/*/; do
    diescope view "$d" --out "fixtures/view/$(basename "$d").html"
  done
  python3 -m http.server -d fixtures/serve 8000
  ```

## Rollout

1. [01_home.feature](01_home.feature): recent runs, GPUs and workloads on Home.
2. [02_run_lists.feature](02_run_lists.feature): columns, order, sorting and pages,
   shared by every list.
3. [03_filter_and_search.feature](03_filter_and_search.feature): filters and search on
   `/runs`.
4. [04_hardware_and_workloads.feature](04_hardware_and_workloads.feature): one GPU or one
   command per page, and the list of workloads.
5. [05_run_page.feature](05_run_page.feature): a run's page, its submitter, its address
   and its files.

## Open questions

- The `<workload>` and `<run>` address formats. (# Proposed)
- 50 runs per page, and 10 each of recent runs and workloads on Home. (# Proposed)
- The strings "Partial", "No runs yet.", "No runs match", "All N runs", "Submitted by
  @login" and "Submitted anonymously". (# Proposed)
- Which lists work without JavaScript. Sorting, filters and search may need a script on
  list pages; run pages never run one.
- Whether local `view` over a large folder gets the same sorting and pages.
