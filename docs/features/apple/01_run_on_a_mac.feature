Feature: Running on a Mac
  As a person with a Mac with Apple silicon
  I want diescope run to measure my command's GPU use with nothing to install
  So that I can see how busy the GPU was, and know what the report leaves out

  # Scenarios tagged @gpu need a Mac with Apple silicon. The others run on any machine,
  # on the unit tests named in each "Test:" line.

  @core @gpu @validation
  Scenario: run on a Mac reports GPU-Util, the clock and GPU power
    When I run "diescope run --report out -- sleep 2" on a Mac with Apple silicon
    Then diescope exits 0
    And "out/report.json" has a number in "results.gpu_util_pct"
    And "measurement.gpu_util_source" is "ioreport-gpuph"
    And "results.gpu_clock_mhz" is the mean clock over powered time in MHz
    And "results.gpu_power_w" is the mean power in watts, or null when GPU energy is unavailable

  @core @gpu @cli
  Scenario: run on a Mac needs no Xcode and no root
    Given a Mac with Apple silicon, the command line tools only and no full Xcode
    When I run "diescope run --report out -- sleep 2" as a user without root
    Then diescope exits 0
    And "out/report.json" has a number in "results.gpu_util_pct"

  # Without a capture there is no DIE-Util, and a blank would read as a reading of 0.
  @core @recorded @validation
  Scenario: A run without a capture says it read no chip counters
    When a Mac run without a capture is written as a report folder "out"
    Then its notes include "chip counters: none"
    And "out/report.json" has "results.die_util_pct" equal to null

  # Test: src/run/report/tests.rs, spans_and_traffic_rows_add_their_columns_and_file.
  @core @recorded @validation
  Scenario: A Mac run's clock and power are recomputed from its folder
    When a Mac run with intervals of differing clocks and energy is written as a report folder "out"
    Then "out/gpu_util.csv" has the columns "gpu_clock_mhz", "gpu_powered_ticks" and "gpu_energy_mj"
    And the clock from those rows equals "results.gpu_clock_mhz" in "out/report.json"
    And the power from those rows equals "results.gpu_power_w" in "out/report.json"

  # Test: src/run/report/tests.rs, zero_energy_over_a_powered_run_reports_no_power.
  @core @recorded @validation
  Scenario: A Mac run whose GPU energy reads 0 while powered reports no power
    When a Mac run whose intervals all read 0 energy, with the GPU powered for part of it, is written as a report folder "out"
    Then "out/report.json" has "results.gpu_power_w" equal to null
    And every "gpu_energy_mj" cell of "out/gpu_util.csv" reads 0

  # Test: src/run/report/tests.rs, the_window_reads_one_energy_channel.
  @core @recorded @validation
  Scenario: The run reads one energy channel for the whole run
    When a Mac run whose intervals carry both Energy Model channels is written as a report folder "out"
    Then its power comes from the one channel "src/collect/mod.rs:window_channel" chooses for the whole run

  # Test: src/collect/apple/tests.rs, the_first_read_marks_the_start_and_each_later_one_is_a_span.
  @core @recorded @validation
  Scenario: The first IOReport read marks the start and each later one is a span
    When a Mac GPU is read through a scripted IOReport source
    Then the first read gives no span
    And each later read is one span from the read before it

  # ============================================================================
  # MEMORY TRAFFIC OVER THE WHOLE RUN
  # ============================================================================

  # Test: src/run/render/tests.rs, memory_traffic_reads_as_a_figure_a_bound_or_a_reason.
  @core @recorded @validation
  Scenario: The memory traffic note reads as a figure, a bound or a reason
    When the memory traffic of a Mac run is a rate, a rate within the resolution of 0, or an error
    Then the note gives the rate with its resolution and its share of the published peak
    And says "under 32 GB/s" for a rate within the resolution of 0
    And gives the reason there is no rate

  # Test: src/collect/apple/tests.rs, an_absent_dcs_channel_is_said_once_and_leaves_the_run_unchanged
  # and a_dcs_channel_that_counted_nothing_is_said_so.
  @core @recorded @validation
  Scenario: A Mac run with no DCS channel says so once
    When a Mac run whose intervals carry no DCS histogram is read
    Then the traffic note is "no memory traffic: IOReport has no PMP / DCS BW / AMCC RD+WR on this Mac"
    And a run whose histograms counted no samples says "no memory traffic: IOReport's DCS histogram counted no samples"

  # Test: src/run/report/tests.rs, spans_and_traffic_rows_add_their_columns_and_file.
  @core @recorded @validation
  Scenario: The report folder holds the DCS inputs only when the channel was read
    When a Mac run whose intervals carry DCS histograms is written as a report folder "out"
    Then "out/dcs.csv" has one row per interval, timed as "gpu_util.csv" is
    When a Mac run whose intervals carry no DCS histogram is written as a report folder "out2"
    Then "out2" has no "dcs.csv"
