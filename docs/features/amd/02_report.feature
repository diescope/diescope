Feature: The MI300X Report
  As a person with an AMD Instinct MI300X
  I want the report folder to hold what it holds on NVIDIA, with AMD's values in its fields
  So that every tool that reads a report folder reads mine

  # ============================================================================
  # THE FOLDER
  # ============================================================================

  @core @recorded @validation
  Scenario: An MI300X report folder holds the four files of schema 1
    Given the report folder "out" written from the copy recording
    Then "out" holds exactly "report.json", "samples.csv", "gpu_util.csv" and "chart.csv"
    And "out/report.json" has "schema" equal to 1

  # ============================================================================
  # WHAT RAN, ON WHAT
  # ============================================================================

  @core @recorded @validation
  Scenario: The report names the MI300X and its table
    Given the report folder "out" written from the copy recording
    Then "out/report.json" has "gpu.name" equal to "AMD Instinct MI300X VF"
    And "gpu.architecture", "gpu.chip" and "gpu.unit_table" equal to "gfx942"
    And "gpu.compute_capability" equal to null

  @core @recorded @validation
  Scenario: The driver is amd-smi's, or null where it gives none
    Given amd-smi gives no driver version
    When the copy recording is written as a report folder "nodriver"
    Then "nodriver/report.json" has "gpu.driver" equal to null

  @core @recorded @validation
  Scenario: The measurement names AMD's sources
    Given the report folder "out" written from the copy recording
    Then "out/report.json" has "measurement.chip_source" equal to "rocprofiler-device"
    And "measurement.gpu_util_source" equal to "amdsmi-polls"
    And "measurement.interval_ms_measured" equal to null

  # GPU-Util is polled from the start on AMD, so the note says so on every run.
  @core @recorded @validation
  Scenario: The GPU-Util note says amd-smi is polled
    Given the report folder "out" written from the copy recording
    Then "out/report.json" has "measurement.gpu_util_note" equal to
      "polled; amd-smi gives a running average with no timestamps, so it's polled"

  # ============================================================================
  # THE UNITS
  # ============================================================================

  # The class decides which side of DIE-Util a unit counts on.
  @core @recorded @validation
  Scenario Outline: Each MI300X unit has its key and class
    Given the report folder "out" written from the copy recording
    Then the unit "<name>" in "out/report.json" has "key" "<key>" and "class" "<class>"

    Examples:
      | name               | key    | class   |
      | Matrix             | tensor | compute |
      | Vector (FP32, int) | fp32   | compute |
      | L2                 | l2     | memory  |
      | LDS                | lds    | memory  |
      | HBM                | dram   | memory  |

  @core @recorded @validation
  Scenario Outline: Each MI300X unit has its meaning
    Given the report folder "out" written from the copy recording
    Then the unit "<name>" in "out/report.json" has "meaning" "<meaning>"

    Examples:
      | name               | meaning                                                                         |
      | Vector (FP32, int) | The pipe that runs 32-bit floating-point math. A unit's note says what else shares it. |
      | L2                 | The GPU's L2 cache.                                                             |
      | LDS                | On-chip shared memory: LDS on AMD, shared memory on NVIDIA.                     |
      | HBM                | The GPU's device memory: HBM or GDDR.                                           |

  # Matrix's "meaning" and every unit's "recipe" wait on the owner's decision, so no
  # scenario here pins them.

  # A unit whose peak isn't confirmed has to say so where the number is read.
  @core @recorded @validation
  Scenario Outline: Each MI300X unit's note says what it reads and over what peak
    Given the report folder "out" written from the copy recording
    Then the note of "<name>" in "out/report.json" is "<note>"

    Examples:
      | name               | note |
      | Matrix             | Matrix: MFMA busy cycles, over 4 a CU a clock (one per SIMD). |
      | Vector (FP32, int) | Vector (FP32, int): every vector ALU instruction, float and integer, over 1.63 a CU a clock, the rate scalar FP32 FMA issued on known work. Each instruction counts once against that rate, so a packed FMA, which does two FMAs a lane, reads about 58% at its full rate. Its peak isn't confirmed yet. |
      | L2                 | L2: requests from the vector caches at 64 bytes each, over 128 bytes a channel a clock across 128 channels. Its peak isn't confirmed yet. |
      | LDS                | LDS: active cycles without bank conflicts, over one a CU a clock. |
      | HBM                | HBM: the firmware's HBM bandwidth utilization, from amd-smi. |

  # The diagnostics give context. None is part of DIE-Util.
  @core @recorded @validation
  Scenario: The diagnostics sit outside DIE-Util
    Given the report folder "out" written from the copy recording
    Then the keys in "results.diagnostics" are "gpu_busy", "cu_busy", "fp32_instructions",
      "dram_l2_to_fabric" and "clock_vs_rated", in that order
    And every diagnostic has "recipe" equal to null
    And "results.die_util_pct" is at least every counter unit's "pct"

  @core @recorded @validation
  Scenario Outline: Each MI300X diagnostic has its key, name and definition
    Given the report folder "out" written from the copy recording
    Then the diagnostic "<key>" in "out/report.json" has "name" "<name>" and "definition" "<definition>"

    Examples:
      | key               | name                | definition |
      | gpu_busy          | GPU busy            | Share of clocks the graphics engine was busy (GRBM_GUI_ACTIVE over GRBM_COUNT). Not part of DIE-Util. |
      | cu_busy           | CU busy             | Share of CU clocks with work on the CU (SQ_BUSY_CU_CYCLES over CUs times clocks). Not part of DIE-Util. |
      | fp32_instructions | FP32 instructions   | FP32 FMA, add, and multiply instructions per CU per clock, times 100: the float part of the vector unit. Not part of DIE-Util. |
      | dram_l2_to_fabric | DRAM (L2 to fabric) | Bytes between L2 and the Infinity Fabric, from the TCC counters, as a share of HBM3's 5.3 TB/s. It includes Infinity Cache hits. Not part of DIE-Util. |
      | clock_vs_rated    | Clock vs rated      | The live clock per XCD as a share of the rated 2,100 MHz. Not part of DIE-Util. |

  # An MI300X has no engines GPU-Util leaves out and no raw counts.
  @core @recorded @validation
  Scenario: Fields with nothing to hold on an MI300X
    Given the report folder "out" written from the copy recording
    Then "out/report.json" has "results.engine_util_pct" equal to null
    And "results.rates" equal to an empty list

  # ============================================================================
  # THE CSVS
  # ============================================================================

  @core @recorded @validation
  Scenario: samples.csv names the MI300X's units and diagnostics
    Given the report folder "out" written from the copy recording
    Then the header of "out/samples.csv" is
      "t_start_s,t_end_s,die_util_pct,tensor_pct,fp32_pct,l2_pct,lds_pct,dram_pct,gpu_busy_pct,cu_busy_pct,fp32_instructions_pct,dram_l2_to_fabric_pct,clock_vs_rated_pct"

  # ============================================================================
  # THE TERMINAL AND THE PAGE
  # ============================================================================

  # The sampler child's CPU time is what the measurement cost on the host.
  @core @recorded @cli
  Scenario: The terminal shows the sampler child's CPU time
    Given a run on an MI300X of 8.0 s whose sampler child used 0.42 s of CPU time
    When the run ends
    Then the terminal shows "  Sampler CPU: 0.42 s"
    And the terminal's first line ends "ran 8.0 s on AMD Instinct MI300X VF (gfx942)"

  @core @recorded @cli
  Scenario: view shows an MI300X run
    Given the report folder "mi" whose report.json has "gpu.name" "AMD Instinct MI300X VF",
      "gpu.chip" "gfx942", "elapsed_s" 8.0, "results.gpu_util_pct" 98.0,
      "results.die_util_pct" 97.5, "results.limiting_unit" "Matrix" and the note
      "HBM source: amd-smi mem_activity_acc"
    When I run "diescope view mi --out page.html"
    Then the page shows "ran 8.0 s on AMD Instinct MI300X VF (gfx942)"
    And the page shows GPU-Util "98.0%", DIE-Util "97.5%" and limiting unit "Matrix"
    And the page shows a utilization gap of "0.5 percentage points"
    And the page shows "Note: HBM source: amd-smi mem_activity_acc."
