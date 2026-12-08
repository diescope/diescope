Feature: Running on an MI300X
  As a person with an AMD Instinct MI300X
  I want diescope run to measure my command's chip use as it does on NVIDIA
  So that I can see how close the MI300X came to its limit beside amd-smi's GPU-Util

  # ============================================================================
  # OPENING THE GPU
  # ============================================================================

  @core @recorded @validation
  Scenario: run opens the AMD GPU where NVML counts none
    Given NVML counts 0 GPUs and amd-smi lists 1 MI300X
    When I run "diescope run --report out -- true"
    Then "out/report.json" has "gpu.unit_table" equal to "gfx942"

  @core @recorded @validation
  Scenario: run opens the AMD GPU where NVML can't load
    Given NVML can't load and amd-smi lists 1 MI300X
    When I run "diescope run --report out -- true"
    Then "out/report.json" has "gpu.unit_table" equal to "gfx942"

  @core @recorded @error
  Scenario: run says when neither vendor has a GPU
    Given NVML counts 0 GPUs and amd-smi lists none
    When I run "diescope run -- true"
    Then diescope exits 2 and writes no report
    And the error is "diescope: no NVIDIA GPU found, and no AMD GPU found (needs a GPU and its driver)"

  # --device numbers GPUs as amd-smi does on an AMD machine.
  @core @recorded @cli
  Scenario: --device names amd-smi's GPU
    Given amd-smi lists 2 MI300X GPUs, at PCI bus IDs "0000:11:00.0" and "0000:c1:00.0"
    When I run "diescope run --device 1 --report out -- true"
    Then "out/report.json" has "gpu.index" equal to 1
    And "gpu.pci_bus_id" equal to "0000:c1:00.0"

  @core @recorded @cli
  Scenario: run's help numbers --device GPUs by either vendor's tool
    When I run "diescope run --help"
    Then the help for "--device" is "Measure GPU N, numbered as nvidia-smi or amd-smi numbers them (0 by default)"

  @core @recorded @error
  Scenario: --device past amd-smi's last GPU is refused
    Given amd-smi lists 2 MI300X GPUs
    When I run "diescope run --device 2 -- true"
    Then diescope exits 2 and writes no report
    And the error is "diescope: no GPU 2 here; GPUs are numbered 0 to 1"

  # ============================================================================
  # KNOWN WORK
  # ============================================================================

  # A unit has to read what the kernel did, by the kernel's own count. Each value is
  # the median sample within the recording's work window.
  @core @recorded @validation
  Scenario Outline: Known work reads as its own count
    When the <recording> recording is read through the MI300X table
    Then its median "<unit>" within the recording's work window is <pct>% within 0.5 percentage points

    Examples:
      | recording  | unit                | pct  |
      | scalar FMA | Vector (FP32, int)  | 99.8 |
      | packed FMA | Vector (FP32, int)  | 57.6 |
      | MFMA       | Matrix              | 97.5 |
      | LDS        | LDS                 | 98.0 |
      | copy       | DRAM (L2 to fabric) | 69.9 |

  # An idle GPU reading busy would put a floor under every DIE-Util.
  @core @recorded @validation
  Scenario: An idle MI300X reads 0 on every counter unit
    When the idle recording is read through the MI300X table
    Then every counter unit's median within the recording's work window is 0%
      within 0.5 percentage points

  # The recorded twin is the scalar FMA row above.
  @core @gpu @validation
  Scenario: run on an MI300X reads scalar FMA on Vector
    Given an MI300X in SPX mode with rocprofiler-sdk 1.1.0
    And "./fma" is a workload of your own that keeps every CU issuing scalar FP32 FMA for 8 s
    When I run "diescope run --report out -- ./fma"
    Then diescope exits 0
    And "results.limiting_unit" in "out/report.json" is "Vector (FP32, int)"

  # ============================================================================
  # GPU-UTIL
  # ============================================================================

  @core @recorded @validation
  Scenario: GPU-Util on an MI300X comes from amd-smi's polls
    When the amd-smi FMA start recording is written as a report folder "out"
    Then "out/report.json" has "measurement.gpu_util_source" equal to "amdsmi-polls"
    And every row of "out/gpu_util.csv" has "source" equal to "amdsmi-polls"

  # amd-smi's figure has no timestamp, so a poll after a long gap would otherwise
  # claim time nobody read.
  @core @recorded @validation
  Scenario: A poll covers at most 1 s before it
    Given amd-smi polls at 1.00 s, 1.05 s and 4.05 s of a run
    When the polls are booked to spans
    Then the second poll covers 1.00 s to 1.05 s and the third 3.05 s to 4.05 s

  # ============================================================================
  # WHOSE WORK IT SEES
  # ============================================================================

  # Device counting covers the whole GPU. No recording holds a second process, so
  # this has no recorded twin.
  @core @gpu @validation
  Scenario: The counters see work a separate process started first
    Given "./fma" is a workload of your own that keeps every CU issuing scalar FP32 FMA for 30 s
    And an MI300X running "./fma" in another process
    When I run "diescope run --report out -- sleep 5"
    Then the unit "Vector (FP32, int)" in "out/report.json" has "pct" over 90

  # The sampler child must sit on the GPU it measures, or it holds memory on
  # another. It needs two GPUs, so it has no recorded twin.
  @core @gpu @validation
  Scenario: The sampler child holds only the GPU it measures
    Given a machine with 2 MI300X GPUs
    When I run "diescope run --device 1 --report out -- sleep 5"
    Then KFD shows the sampler child holding memory on GPU 1 and none on GPU 0

  # ============================================================================
  # THE INTERVAL
  # ============================================================================

  # HBM's accumulator ticks every 1 ms, so a shorter sample holds too few ticks.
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
    When the scalar FMA recording is written as a report folder "out" at 10 ms
    Then "out/report.json" has "measurement.interval_ms" equal to 10
