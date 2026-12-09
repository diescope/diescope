Feature: Running on a Mac Without xctrace
  As a person with a Mac with Apple silicon
  I want diescope run to measure my command's GPU-Util with nothing to install
  So that I get the same report folder an NVIDIA run gives, and can see what it leaves out

  # ============================================================================
  # THE REPORT FOLDER
  # ============================================================================

  @core @gpu @validation
  Scenario: run on a Mac writes the report folder with GPU-Util from IOReport
    When I run "diescope run --report out -- sleep 2" on a Mac with Apple silicon
    Then diescope exits 0
    And "out" holds exactly "report.json", "samples.csv", "gpu_util.csv" and "chart.csv"
    And "out/report.json" has "schema" equal to 1
    And "results.gpu_util_pct" is a number
    And "measurement.gpu_util_source" is "ioreport-gpuph"
    And "measurement.chip_source" is "off"
    And "results.die_util_pct" is null

  @core @recorded @validation
  Scenario: A recorded Mac run without a capture writes the report folder
    When a recorded Mac run without a capture is written as a report folder "out"
    Then "out" holds exactly "report.json", "samples.csv", "gpu_util.csv" and "chart.csv"
    And "out/report.json" has "measurement.gpu_util_source" equal to "ioreport-gpuph"
    And "measurement.chip_source" equal to "off"

  # Neither can have a recorded twin: what they check is the Mac they run on.
  @core @gpu @cli
  Scenario: run on a Mac needs no Xcode and no root
    Given a Mac with Apple silicon, the command line tools only and no full Xcode
    When I run "diescope run --report out -- sleep 2" as a user without root
    Then diescope exits 0
    And "out/report.json" has a number in "results.gpu_util_pct"

  # ============================================================================
  # WHAT REPORT.JSON HOLDS
  # ============================================================================

  @core @recorded @validation
  Scenario: The M1 Ultra is named by its chip and core count
    When a recorded Mac run on the M1 Ultra with 48 GPU cores is written as a report folder "out"
    Then "out/report.json" has "gpu.name" equal to "Apple M1 Ultra (48-core GPU)"
    And "gpu.chip" equal to "Apple M1 Ultra"
    And "gpu.architecture" equal to "G13X"
    And "gpu.unit_table" equal to "xctrace:m1-ultra"

  @core @recorded @validation
  Scenario: The M4 Max is named by its chip and core count
    When a recorded Mac run on the M4 Max with 40 GPU cores is written as a report folder "out"
    Then "out/report.json" has "gpu.name" equal to "Apple M4 Max (40-core GPU)"
    And "gpu.chip" equal to "Apple M4 Max"
    And "gpu.architecture" equal to "G16X"
    And "gpu.unit_table" equal to "xctrace"

  @core @recorded @validation
  Scenario: A Mac with no CPU brand string names its GPU "Apple GPU"
    When a recorded Mac run with no CPU brand string and 40 GPU cores is written as a report folder "out"
    Then "out/report.json" has "gpu.name" equal to "Apple GPU (40-core GPU)"
    And "gpu.chip" equal to ""
    And "gpu.unit_table" equal to "xctrace"

  # The NVIDIA fields a Mac has no value for are null or empty, never made up.
  @core @recorded @validation
  Scenario: The fields a Mac GPU has no value for
    When a recorded Mac run without a capture, run with "--interval-ms 5", is written as a
      report folder "out"
    Then "out/report.json" has "gpu.index" equal to 0 and "gpu.pci_bus_id" equal to ""
    And "gpu.compute_capability" equal to null
    And "gpu.driver" equal to "macOS " followed by the macOS version
    And "measurement.interval_ms" equal to 5
    And "measurement.interval_ms_measured" and "measurement.gpu_util_note" equal to null

  # Without a capture there is no DIE-Util, and a blank would read as a reading of 0.
  @core @recorded @validation
  Scenario: A run without a capture says it read no chip counters
    When a recorded Mac run without a capture is written as a report folder "out"
    Then "notes" in "out/report.json" includes "chip counters: none"
    And these fields of "results" are null: "die_util_pct", "compute_util_pct",
      "memory_util_pct", "engine_util_pct", "limiting_unit", "limiting_class",
      "gap_points", "chip_coverage", "units", "diagnostics" and "rates"

  # ============================================================================
  # THE CSVS
  # ============================================================================

  @core @recorded @validation
  Scenario: gpu_util.csv holds the IOReport spans behind GPU-Util
    When a recorded Mac run without a capture is written as a report folder "out"
    Then the header of "out/gpu_util.csv" is "t_start_s,t_end_s,gpu_util_pct,source"
    And every row's "source" is "ioreport-gpuph"
    And GPU-Util from "gpu_util.csv", over the run, equals "results.gpu_util_pct" in
      "report.json" within 1e-6 percentage points

  @core @recorded @validation
  Scenario: samples.csv and chart.csv carry no DIE-Util without a capture
    When a recorded Mac run without a capture is written as a report folder "out"
    Then "out/samples.csv" holds only the header "t_start_s,t_end_s,die_util_pct"
    And every "die_util_pct" cell of "out/chart.csv" is empty

  @core @recorded @validation
  Scenario: The first IOReport read marks the start and each later one is a span
    Given successful IOReport reads with nonzero total residency
    When a Mac GPU is read through a recorded IOReport source
    Then the first read gives no span
    And each read after the baseline gives one span, from the read before it to this one
    And a read whose GPUPH residency is 30% in powered states and 70% off reads 30% GPU-Util
