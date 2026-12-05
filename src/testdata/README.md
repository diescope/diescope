# Recorded runs

- `m4max_full/`, `m4max_generate/`: the files `diescope run --counters xctrace` wrote on
  an M4 Max (40-core GPU, macOS 27.2.1, xctrace 27.2 (27B52), counter profile 13): the
  report, `counters.csv`, `diagnostics.json`, `gpu_util.csv`, `samples.csv` and the
  command's stdout. Each was recorded with `--capture-s 10`; the folder's other flags and
  the load's build were not recorded.
  - `m4max_full/`: an FMA load (`load fma 20 1`: 20 s, its output in `stdout.txt`),
    recorded 2026-11-18.
  - `m4max_generate/`: a `llama-bench` token-generation run of a 7B Q4_K_M model
    (`-n 256 -r 5 -ngl 99 -fa 1`), recorded 2026-11-19.
  - In both `report.json` files the `diescope.commit` field (the build that wrote them)
    is masked with forty zeros; the recorded value named a build that is not in this
    repository, and nothing asserts on the field. Paths in `command` were already replaced with
    `<dir1>` and `<dir2>` in the recording.
