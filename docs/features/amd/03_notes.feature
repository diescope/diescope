Feature: The MI300X Notes
  As a person with an AMD Instinct MI300X
  I want the report's notes to say how the MI300X was read and what was dropped
  So that I know how far to trust each number

  # ============================================================================
  # HOW IT WAS READ
  # ============================================================================

  @core @recorded @validation
  Scenario: The notes name rocprofiler-sdk's version and how it reads
    When the copy recording is written as a report folder "out" at 10 ms
    Then the notes in "out/report.json" include "rocprofiler-sdk 1.1.0 device counting: cumulative reads every 10 ms, differenced; a sample's edges are each read's midpoint"

  @core @recorded @validation
  Scenario: The notes state the glitch filter
    When the copy recording is written as a report folder "out"
    # Proposed
    Then the notes in "out/report.json" include "Glitch filter: samples with Matrix, Vector, L2 or LDS over 100% and CU busy under 1% are dropped and counted"

  # The two sources aren't the same measurement: one is each sample's mean, the
  # other a running average of about 100 ms.
  @core @recorded @validation
  Scenario Outline: The notes say where HBM came from
    Given amd-smi <condition>
    When the copy recording is written as a report folder "out"
    # Proposed
    Then the notes in "out/report.json" include "<note>"

    Examples:
      | condition                                   | note                                                                                                     |
      | 26.2 answers the accumulator                | HBM source: amd-smi mem_activity_acc                                                                     |
      | 26.2 answers no accumulator                 | HBM source: amd-smi umc_activity; accumulator: unreadable                                                |
      | 27.2.0, whose metrics layout isn't recorded | HBM source: amd-smi umc_activity; this amd-smi is 27.2.0 and its metrics layout is recorded on 26.2 only |

  # ============================================================================
  # WHAT WAS DROPPED
  # ============================================================================

  # Two thresholds drop a sample. The glitch filter tests the four counter units, not
  # HBM: one over 100% with CU busy under 1%. HBM from the accumulator is a mean over N
  # ticks and is dropped only above 100 + 1/N percent, one tick's rounding.
  #
  # "N chip samples were" and "the chip counters misbehaved on this run:" are the
  # notes every vendor writes. The MI300X supplies only the reason after them.
  @core @recorded @validation
  Scenario: Samples dropped as glitches are counted in the notes
    Given 2 of 100 chip samples read over 100% on Matrix while "CU busy" reads under 1%
    When the run is written as a report folder "out"
    # Proposed
    Then the notes in "out/report.json" include "2 chip samples were dropped as glitches: Matrix, Vector, L2 or LDS over 100% with CU busy under 1%"
    And the notes include "the chip counters misbehaved on this run: 2.0% of samples were dropped as glitches: Matrix, Vector, L2 or LDS over 100% with CU busy under 1%"

  # A sample without HBM has no DIE-Util, since HBM is one of its units.
  # 3 of 300 is 1.0%. Only shares above 1.0% mark the run.
  @core @recorded @validation
  Scenario Outline: Samples dropped without an HBM reading are counted in the notes
    Given 3 of 300 chip samples whose HBM reading <miss>
    When the run is written as a report folder "out"
    # Proposed
    Then the notes in "out/report.json" include "3 chip samples were dropped, HBM missing: <why>"
    And no note in "out/report.json" starts "the chip counters misbehaved on this run"

    Examples:
      | miss                                                          | why                              |
      | failed with amd-smi status 2, which amd-smi gives no text for | amd-smi status 2                 |
      | amd-smi marked unavailable                                    | amd-smi marks HBM unavailable    |
      | came from an accumulator that didn't tick                     | accumulator tick count unchanged |
      | rose 202 over 2 accumulator ticks: 101.0%, above 100.5%      | HBM mean over 100% + 1/ticks     |
      | had no amd-smi reading overlapping the sample                 | no HBM reading over the sample   |
      | had no earlier accumulator reading to compare                 | no earlier accumulator reading   |
      | came from a libamd_smi with no known metrics layout           | metrics layout unknown           |

  # One tick's rounding can put a full-bandwidth mean just over 100%.
  @core @recorded @validation
  Scenario: An HBM mean within 100 + 1/ticks percent is kept
    Given a sample whose only HBM reading rose 201 over 2 accumulator ticks: 100.5%
    When the run is written as a report folder "out"
    Then the sample is in "out/samples.csv" with "dram_pct" 100.5
    And no note in "out/report.json" starts "1 chip sample was dropped, HBM missing"

  # ============================================================================
  # OTHER PROCESSES
  # ============================================================================

  # amd-smi's process list isn't read, so no other process is claimed.
  @core @recorded @validation
  Scenario: An MI300X report claims no other process on the GPU
    When the copy recording is written as a report folder "out"
    Then no note in "out/report.json" includes "compute context on this GPU"
