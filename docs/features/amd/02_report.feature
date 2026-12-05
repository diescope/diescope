Feature: The MI300X Report
  As a person with an AMD Instinct MI300X
  I want the report to name the GPU, its units and where each reading came from
  So that I can tell what each number measured and how far to trust it

  Background:
    Given the report folder "out" written from the calib-copy recording

  # ============================================================================
  # WHAT RAN, ON WHAT
  # ============================================================================

  @core @recorded @validation
  Scenario: The report names the MI300X and its table
    Then "out/report.json" has "gpu.name" equal to "AMD Instinct MI300X VF"
    And "gpu.chip" and "gpu.unit_table" equal to "gfx942"
    And "measurement.chip_source" equal to "rocprofiler-device"

  # ============================================================================
  # THE UNITS
  # ============================================================================

  # The class decides which side of DIE-Util a unit counts on.
  @core @recorded @validation
  Scenario Outline: Each MI300X unit has its class
    Then the unit "<name>" in "out/report.json" has "key" "<key>" and "class" "<class>"

    Examples:
      | name               | key    | class   |
      | Matrix             | tensor | compute |
      | Vector (FP32, int) | fp32   | compute |
      | L2                 | l2     | memory  |
      | LDS                | lds    | memory  |
      | HBM                | dram   | memory  |

  # The diagnostics give context. None is part of DIE-Util.
  @core @recorded @validation
  Scenario: The diagnostics sit outside DIE-Util
    Then "results.diagnostics" holds "gpu_busy", "cu_busy", "fp32_instructions",
      "dram_l2_to_fabric" and "clock_vs_rated"
    And "results.die_util_pct" is at least every counter unit's mean

  # The recordings hold the chip counters but no amd-smi HBM readings from the same
  # window, so these scenarios replay DIE-Util from the counter units alone; HBM's
  # reading is covered by the amd-smi recordings and the notes below.

  # A unit whose peak isn't confirmed has to say so where the number is read.
  @core @recorded @validation
  Scenario: Units not checked on known work say so in their note
    Then the note of "L2" in "out/report.json" includes "Its peak isn't confirmed yet"
    And the note of "Vector (FP32, int)" includes "Each instruction counts once against that rate"

  # ============================================================================
  # HBM'S SOURCE
  # ============================================================================

  # The two sources aren't the same measurement: one is each sample's mean, the other
  # a running average of about 100 ms.
  @core @recorded @validation
  Scenario Outline: The notes say where HBM came from
    Given amd-smi <condition>
    When the calib-copy recording is written as a report folder "out"
    # Proposed
    Then the notes in "out/report.json" include "<note>"

    Examples:
      | condition                                     | note                                                         |
      | 26.2 answers the accumulator                  | HBM source: amd-smi mem_activity_acc                         |
      | 26.2 answers no accumulator                   | HBM source: amd-smi umc_activity; accumulator: unreadable    |
      | 26.1, whose metrics layout isn't checked      | HBM source: amd-smi umc_activity; layout checked: 26.2 only  |

  # ============================================================================
  # TRUST
  # ============================================================================

  # No calibration record fits an MI300X, so the strict label holds.
  @core @recorded @validation
  Scenario: An MI300X run is unvalidated
    Then the notes in "out/report.json" include "Calibration: unvalidated; record: none for this GPU, driver and unit table"

  # `run` has no control run on any vendor, so no slowdown is printed.
  @core @recorded @validation
  Scenario: The terminal shows the sampler's CPU time and the report no slowdown
    Then the sampler's CPU time is printed in the terminal
    And "out/report.json" holds no slowdown estimate

  @core @recorded @cli
  Scenario: view shows an MI300X run
    When I run "diescope view out --out page.html"
    Then the page shows the run's GPU-Util, DIE-Util and limiting unit
