Feature: Capturing Chip Counters on a Mac
  As a person measuring a Mac's GPU
  I want run --counters xctrace to read the chip counters for a window of my run
  So that I can see how close the GPU came to its peak, and how far to trust that

  # Scenarios tagged @gpu need a Mac with Apple silicon and full Xcode. The others run on
  # the unit tests named in each "Test:" line.

  @core @gpu @validation
  Scenario: A capture on a Mac gives DIE-Util for its window
    When I run "diescope run --counters xctrace --capture-s 5 --report out -- <a 10 s Metal load>" on a Mac with full Xcode
    Then "out/report.json" has a number in "results.die_util_pct"
    And "measurement.chip_source" is "xctrace (experimental, captured window)"

  # Bins that cover under 90% of the run can't speak for all of it.
  # Test: src/collect/apple/units/tests.rs, a_run_longer_than_the_capture_reads_partial;
  # src/run/render/tests.rs, a_partial_run_says_partial_first.
  @core @recorded @validation
  Scenario: A capture shorter than the run gives a partial result
    When a capture whose kept bins cover under 90% of the run is written as a report folder "out"
    Then "out/report.json" has "results.chip_coverage" below 0.9
    And run's first line says "partial (counters covered N% of the run)"

  # Test: src/collect/apple/units/tests.rs, a_bin_with_one_row_is_left_out,
  # a_short_bin_between_bins_with_rows_is_kept and a_diagnostic_below_95_percent_or_gone_leaves_the_bin_out.
  @core @recorded @validation
  Scenario: A bin at an edge of the counter's rows with under 95% of its rows is left out
    When the bins of a capture are read
    Then a bin at an edge of a counter's rows holding under 95% of its typical row count is left out
    And a short bin between two bins with rows is kept

  # Test: src/collect/apple/units/tests.rs, every_counter_has_a_row_in_every_bin_with_the_bins_fate.
  @core @recorded @validation
  Scenario: counters.csv has a row for every counter in every 100 ms bin
    When a capture is written as a report folder "out"
    Then "out/counters.csv" has one row for each counter in each bin, kept or left out, with the reason

  # Test: src/run/capture/tests.rs, a_capture_is_summarized_and_reported_with_its_notes.
  @core @recorded @validation
  Scenario: The notes give the window, the bins left out, the start and the save time
    When a capture is summarized and reported
    Then the notes include "Chip counters: xctrace capture, experimental"
    And "Capture bins left out"
    And "Capture start: requested"
    And "Trace stop and save after run"

  # Test: src/run/capture/tests.rs, a_command_that_ends_before_the_capture_is_due_never_starts_it
  # and a_command_that_ends_while_the_capture_starts_says_so.
  @core @recorded @validation
  Scenario: A command that ends before the capture is due never starts it
    When the command ends before --capture-at
    Then no capture starts

  # ============================================================================
  # UNITS BY CHIP
  # ============================================================================

  # Test: src/collect/apple/units/tests.rs, the_m1_ultra_layout_holds_both_units_in_table_order
  # and recorded_bins_sum_to_both_counters.
  @core @recorded @validation
  Scenario: On the M1 Ultra the unit is FP32+FP16
    When the recorded M1 Ultra counter table is laid out
    Then its compute unit is FP32+FP16, the F32 and F16 counters summed
    And its unit table is "xctrace:m1-ultra"

  # Test: src/collect/apple/units/tests.rs, an_m4_max_unit_is_fp32_alone.
  @core @recorded @validation
  Scenario: On the M4 Max the compute unit is FP32 alone
    When the recorded M4 Max counter table is laid out
    Then its compute unit is FP32

  # Test: src/collect/apple/units/tests.rs, a_recorded_generate_reads_memory_limited.
  @core @recorded @validation
  Scenario: On the M4 Max a memory-bound run reads memory limited
    When a recorded token-generation capture on the M4 Max is summarized
    Then its limiting unit is External memory

  # Test: src/collect/apple/units/tests.rs, a_chip_without_a_peak_entry_has_no_memory_unit
  # and an_unlisted_chip_layout_holds_the_compute_unit_only.
  @core @recorded @validation
  Scenario: A chip or core count with no published peak has no memory unit
    When a capture is laid out for a chip or core count with no published peak
    Then the layout holds the compute unit only

  # Test: src/collect/apple/units/tests.rs, the_recorded_m4_max_table_has_84_counters_and_the_bandwidth_ones.
  @core @recorded @validation
  Scenario: A table with no GPU Bandwidth counter has no memory unit
    When a capture is laid out from a counter table with no bandwidth counter
    Then the layout has no External memory unit

  # ============================================================================
  # THE RECORDS A RUN KEEPS
  # ============================================================================

  @core @gpu @validation
  Scenario: A capture keeps its counter table, xctrace's log and its diagnostics
    When I run "diescope run --counters xctrace --capture-s 10 --report out -- <a 10 s Metal load>" on a Mac with full Xcode
    Then "out" holds "counters.csv", "xctrace.log" and "diagnostics.json", each not empty

  # Test: src/collect/apple/xctrace_chip/tests.rs, a_ring_over_a_second_late_closes_its_sample_short_and_is_noted
  # and a_capture_with_a_far_ring_reports_and_notes_it.
  @core @recorded @validation
  Scenario: A ring that arrives over a second after its sample is noted, not fatal
    Given a capture whose last ticks hold a ring over a second after the sample's other rings
    When the capture is read
    Then the run does not fail for it
    And the late rows are left out and noted

  @core @gpu @validation
  Scenario: --keep-capture keeps the trace
    When I run "diescope run --counters xctrace --capture-s 5 --keep-capture kept --report out -- <a 10 s Metal load>" on a Mac with full Xcode
    Then "kept" holds the trace, the template and "record.log"

  @core @gpu @error
  Scenario: A capture stopped by a signal moves its files to the --keep-capture folder
    When I run "diescope run --counters xctrace --capture-s 20 --keep-capture kept -- <a 30 s Metal load>" on a Mac with full Xcode and send SIGINT 10 s into the recording
    Then the exit code is 130
    And "kept" holds "record.log" and "xctrace.log"
    And the scratch folder is gone

  @core @gpu @error
  Scenario: A capture that fails keeps its scratch folder and names it
    When xctrace is killed during a capture
    Then the error contains "xctrace's records are in <scratch folder>"
    And the next run says "diescope: earlier xctrace captures left records in <scratch folder>; delete them when you no longer need them"
