Feature: Running on a Mac With xctrace
  As a person measuring a Mac's GPU
  I want run --counters xctrace to read the chip counters for a window of my run
  So that I get DIE-Util for that window in the same report folder, and know how far it covers

  # ============================================================================
  # THE CAPTURE
  # ============================================================================

  @core @gpu @validation
  Scenario: A capture on a Mac gives DIE-Util for its window
    When I run "diescope run --counters xctrace --capture-s 5 --report out -- <a 10 s Metal load>" on a Mac with full Xcode
    Then diescope exits 0
    And "out" holds exactly "report.json", "samples.csv", "gpu_util.csv" and "chart.csv"
    And "out/report.json" has a number in "results.die_util_pct"
    And "measurement.chip_source" is "xctrace (experimental, captured window)"
    And "measurement.gpu_util_source" is "ioreport-gpuph"

  @core @recorded @validation
  Scenario: A recorded M4 Max capture writes DIE-Util and its units
    When the recorded M4 Max capture is written as a report folder "out"
    Then "out/report.json" has "measurement.chip_source" equal to "xctrace (experimental, captured window)"
    And "results.units" holds, in order, "fp32" named "FP32" of class "compute" and
      "external_memory" named "External memory" of class "memory"
    And the "fp32" unit's "recipe" is {"metric": "F32 Utilization"}
    And the header of "out/samples.csv" starts "t_start_s,t_end_s,die_util_pct,fp32_pct,external_memory_pct"
    And "results.engine_util_pct" is null and "results.rates" is []
    And "gpu.compute_capability", "measurement.interval_ms_measured" and
      "measurement.gpu_util_note" are null

  @core @recorded @validation
  Scenario Outline: --capture-s sets the capture limit in whole seconds, 5 by default
    When a recorded capture run with "diescope run --counters xctrace <flag> --report out -- <workload>" is written
    Then "notes" in "out/report.json" includes a note that ends "capture limit: <s> s"
    And the capture records for at most <s> s

    Examples:
      | flag          | s  |
      |               | 5  |
      | --capture-s 1 | 1  |
      | --capture-s 20 | 20 |

  @core @recorded @validation
  Scenario Outline: --capture-at starts the capture finite seconds greater than zero into the run
    When a recorded capture run with "diescope run --counters xctrace <flag> --report out -- <workload>",
      where the workload runs 10 s, is written
    Then the capture starts <start>
    And "notes" in "out/report.json" includes a note that starts "Capture start: requested <s> s; actual "

    Examples:
      | flag              | s    | start                                  |
      |                   | 0    | before the command, at 0 s or earlier  |
      | --capture-at 0.5  | 0.5  | no earlier than 0.5 s into the run     |
      | --capture-at 2    | 2    | no earlier than 2 s into the run       |
      | --capture-at 7.25 | 7.25 | no earlier than 7.25 s into the run    |

  # A capture shorter than the run can't speak for all of it.
  @core @recorded @validation
  Scenario: A capture whose bins cover under 90% of the run gives a partial result
    When a recorded capture whose kept bins cover under 90% of the run is written as a report folder "out"
    Then "out/report.json" has "results.chip_coverage" below 0.9
    And run's first line says "partial (counters covered N% of the run)"

  @core @recorded @validation
  Scenario: A bin at an edge of the counter's rows with under 95% of its rows is left out
    When the 100 ms bins of a recorded capture are read
    Then a bin that starts before the run or ends after it is left out: in a run from 0 to
      10 s, the bin 9.9 to 10.0 s is kept and 9.95 to 10.05 s is left out
    And a bin at an edge of a counter's rows holding under 95% of its typical row count is left out
    And a bin between two bins with rows is kept with fewer rows when it passes every other rule
    And a bin counts only when every unit's counter is in it and IOReport covers half of it or more
    And a kept bin's FP32 is the counter's mean over the bin times the share of the bin the GPU
      was powered: 40% with the GPU powered half the bin reads 20%

  @core @recorded @validation
  Scenario: A bin with a counter from fewer ring buffers than the chip has is left out
    Given a recorded capture with one bin whose counter came from fewer ring buffers than the
      chip has, with every unit's counter in it and IOReport covering all of it
    When the capture is written as a report folder "out"
    Then that bin is left out
    And the "Capture bins left out: " note counts it after "counter from fewer ring buffers than the chip has: "

  # Proposed: the wording of every note below.
  @core @recorded @validation
  Scenario: The notes give the window, the bins left out and the start
    When a recorded capture is written as a report folder "out"
    Then "notes" in "out/report.json" includes "Chip counters: xctrace capture, experimental, undocumented counter path; window: A to B s after the counters started; capture limit: N s"
    And "Capture bins left out: N of 100 ms; outside the run: N; unusable sample: N; cut by signal: N; counter from fewer ring buffers than the chip has: N; counter under 95% of its rows: N; IOReport missing: N; counter missing: N; counter with no mean: N; counter mean not finite: N; no sample emitted: N"
    And "Capture start: requested S s; actual S s; capture limit: N s; IOReport pause: S s"
    And no note is "chip counters: none"

  # Proposed: the note's wording.
  @core @recorded @validation
  Scenario: A capture whose export outgrows the reader's memory is cut, not failed
    When a recorded capture whose export holds more than 256 MiB of distinct values is written as a report folder "out"
    Then diescope exits 0 and "out/report.json" holds the bins read before the cut
    And "notes" includes "Export read to A s, the rest left out: distinct values over 256 MiB; rows left out: N"
    And "results.chip_coverage" counts only the bins kept

  # Proposed: the note's wording.
  @core @recorded @validation
  Scenario Outline: The save note says when xctrace saved and how the counters were read
    When a recorded capture that <saved> and whose counters were read from <read> is written
      as a report folder "out"
    Then "notes" in "out/report.json" includes "<note>"

    Examples:
      | saved | read | note |
      | saved 2.5 s after the run | xctrace export | xctrace save: 2.5 s after the run; counters read from: export |
      | stopped at its capture limit before the run ended | xctrace export | xctrace save: at capture limit, before the run ended; counters read from: export |

  # Proposed: the note's wording.
  @core @recorded @validation
  Scenario: Rows over a second late are left out and noted, not fatal
    Given a recorded capture whose last ticks hold rows over a second after their sample
    When the capture is written as a report folder "out"
    Then the run does not fail for it
    And "notes" includes "Late rows left out: N; samples affected: N"

  # Proposed: the note's wording.
  @core @recorded @validation
  Scenario Outline: Rows without a value, from a duplicate ring or with a bad ring are noted
    Given a recorded capture with <none> rows without a value, <dup> from a ring its sample
      already had and <bad> with a bad ring
    When the capture is written as a report folder "out"
    Then <result>

    Examples:
      | none | dup | bad | result |
      | 3    | 0   | 0   | "notes" includes "Malformed rows left out: 3 without a value, 0 duplicate ring, 0 bad ring" |
      | 2    | 1   | 4   | "notes" includes "Malformed rows left out: 2 without a value, 1 duplicate ring, 4 bad ring" |
      | 0    | 0   | 0   | no note starts "Malformed rows left out: " |

  # ============================================================================
  # STOPS, FAILURES AND KEPT TRACES
  # ============================================================================

  # Proposed: the note's wording.
  @core @gpu @error
  Scenario: A stop during the capture gives a report with no chip counters
    When I run "diescope run --counters xctrace --capture-s 10 --report out -- sleep 30" on a Mac with full Xcode
    And I send SIGINT 3 s later
    Then diescope exits 130
    And "out/report.json" has "stopped_by_signal" equal to 2 and "results.die_util_pct" equal to null
    And "notes" includes "Chip counters: none; xctrace capture cut by stop"

  @core @gpu @validation
  Scenario: --keep-capture keeps the trace
    When I run "diescope run --counters xctrace --capture-s 5 --keep-capture kept --report out -- <a 10 s Metal load>" on a Mac with full Xcode
    Then "kept" holds the trace, its template and "record.log"
    And run prints "  Xctrace capture: kept"
    And "out" holds exactly "report.json", "samples.csv", "gpu_util.csv" and "chart.csv"

  @core @gpu @error
  Scenario: A capture stopped by a signal moves its files to the --keep-capture folder
    When I run "diescope run --counters xctrace --capture-s 20 --keep-capture kept -- <a 30 s Metal load>" on a Mac with full Xcode and send SIGINT 10 s into the recording
    Then diescope exits 130
    And "kept" holds "record.log" and "xctrace.log"

  # Proposed: both messages' wording.
  @core @gpu @error
  Scenario: A capture that fails keeps its records and names the folder
    When xctrace is killed during a capture on a Mac with full Xcode
    Then the error contains "retained xctrace records: <folder>"
    And the next run says "diescope: retained xctrace records from earlier captures: <folder>"
