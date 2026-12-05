Feature: Errors on an MI300X
  As a person with an AMD GPU
  I want each unsupported GPU, mode or option named before anything runs
  So that I don't read a number from a table made for another chip

  # ============================================================================
  # OPTIONS
  # ============================================================================

  # HBM's accumulator ticks every 1 ms, so a shorter sample holds too few ticks to
  # average. `run` takes 1 to 10 ms, which leaves 10 on an MI300X.
  @core @recorded @error
  Scenario Outline: --interval-ms under 10 is refused on an MI300X
    When I run "diescope run --interval-ms <ms> -- true" on an MI300X
    Then diescope exits 2 and writes no report
    And the error is "diescope: --interval-ms needs at least 10 on AMD, got <ms>"

    Examples:
      | ms |
      | 1  |
      | 5  |
      | 9  |

  @core @recorded @cli
  Scenario: --interval-ms 10 runs on an MI300X
    When the calib-fma recording is written as a report folder "out" at 10 ms
    Then "out/report.json" has "measurement.interval_ms" equal to 10

  # ============================================================================
  # GPUS AND MODES WITHOUT A TABLE
  # ============================================================================

  # The table's counts and peaks are the MI300X's. Another gfx942 part has others.
  @core @recorded @error
  Scenario Outline: run refuses an AMD GPU that isn't an MI300X
    Given amd-smi lists GPU 0 as "<name>" on "<arch>"
    When I run "diescope run -- true"
    Then diescope exits 2 and writes no report
    And the error is "diescope: no AMD counter table for <name>; table: MI300X"

    Examples:
      | name                | arch    |
      | AMD Instinct MI300A | gfx942  |
      | AMD Instinct MI325X | gfx942  |
      | AMD Radeon RX 7900  | gfx1100 |

  # The name alone could be a VF's or a rename. The MI300X's PCI device IDs are
  # 0x74a1 (the GPU) and 0x74b5 (its SR-IOV virtual function).
  @core @recorded @error
  Scenario: run refuses a GPU named MI300X with another PCI device ID
    Given amd-smi lists GPU 0 as "AMD Instinct MI300X" on "gfx942" with PCI device ID 0x74a2
    When I run "diescope run -- true"
    Then diescope exits 2 and writes no report
    And the error is "diescope: no AMD counter table for AMD Instinct MI300X; PCI device ID: 0x74a2; table: 0x74a1, 0x74b5"

  # CPX splits the GPU into 8 parts of one XCD each; the table's peaks are for 8.
  @core @recorded @error
  Scenario: run refuses an MI300X in CPX mode
    Given an MI300X whose rocprofiler-sdk device has 1 XCD
    When I run "diescope run -- true"
    Then diescope exits 2 and writes no report
    And the error is "diescope: MI300X device has 1 XCD; table: 8 (SPX)"

  # HBM is a unit of DIE-Util, so without it there's no DIE-Util to give.
  @core @recorded @error
  Scenario: run refuses an MI300X that gives no HBM reading
    Given an MI300X whose amd-smi answers neither the accumulator nor umc_activity
    When I run "diescope run -- true"
    Then diescope exits 2 and writes no report
    And the error is "diescope: amd-smi gives no HBM reading for AMD Instinct MI300X VF"

  # ============================================================================
  # ANOTHER READER
  # ============================================================================

  # Device counting takes one profiler at a time. Testing it needs a real second
  # reader, so it has no recorded twin.
  @core @gpu @error
  Scenario: run says when another profiler holds the MI300X's counters
    Given an MI300X with rocprofv3 counting on GPU 0
    When I run "diescope run -- sleep 2"
    Then diescope exits 2 and writes no report
    And the error names rocprofiler-sdk's refusal
