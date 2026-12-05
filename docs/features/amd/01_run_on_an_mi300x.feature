Feature: Running on an MI300X
  As a person with an AMD Instinct MI300X
  I want diescope run to measure my command's chip use as it does on NVIDIA
  So that I can see how close the MI300X came to its limit beside amd-smi's GPU-Util

  # The calib recordings are device counting reads at 100 ms on an MI300X running a
  # known-work kernel (src/collect/amd/testdata/). Each value below is what the
  # known_work_reads_as_measured test holds them to: the median sample within the
  # recording's work window (its "# window:" line).
  #
  # The @gpu scenarios run ./work, a known-work kernel built with
  # "/opt/rocm/bin/hipcc -O3 --offload-arch=gfx942 -o work work.hip".

  # ============================================================================
  # KNOWN WORK
  # ============================================================================

  # A unit has to read what the kernel did, by the kernel's own count.
  @core @recorded @validation
  Scenario Outline: Known work reads as its own count
    When the <recording> recording is read through the MI300X table
    Then its median "<unit>" within the recording's work window is <pct>% within 0.5 percentage points

    Examples:
      | recording  | unit                | pct  |
      | calib-fma  | Vector (FP32, int)  | 99.9 |
      | calib-pk   | Vector (FP32, int)  | 57.5 |
      | calib-mfma | Matrix              | 97.5 |
      | calib-lds  | LDS                 | 98.0 |
      | calib-copy | DRAM (L2 to fabric) | 69.9 |

  # An idle GPU reading busy would put a floor under every DIE-Util.
  @core @recorded @validation
  Scenario: An idle MI300X reads 0 on every unit
    When the calib-idle recording is read through the MI300X table
    Then every counter unit's median within the recording's work window is 0% within 0.5 percentage points

  # A packed FMA does two FMAs a lane and counts once. At its full rate it reads about
  # 58%, and the plan says so rather than calling the unit FLOPs.
  @core @recorded @validation
  Scenario: A packed FMA counts once on Vector
    When the calib-pk recording is read through the MI300X table
    Then its median "Vector (FP32, int)" within the recording's work window is under 60%
    And its median "FP32 instructions" within that window is under 100%

  # The recorded twin is the calib-fma row above. The 5-point tolerance is proposed:
  # a run's whole window includes launch and exit.
  @core @gpu @validation
  Scenario: run on an MI300X reports DIE-Util for scalar FMA
    Given an MI300X in SPX mode with ROCm 7.2.4
    When I run "diescope run --report out-fma -- ./work fma 8"
    Then diescope exits 0
    And "Vector (FP32, int)" in "out-fma/report.json" is within 5 points of the kernel's own rate over 1.63

  # ============================================================================
  # GPU-UTIL
  # ============================================================================

  @core @recorded @validation
  Scenario: GPU-Util on an MI300X comes from amd-smi's polls
    When the amdsmi-fma-start recording is written as a report folder "out"
    Then "out/report.json" has "measurement.gpu_util_source" equal to "amdsmi-polls"
    And "out/gpu_util.csv" has one row per booked span with "source" equal to "amdsmi-polls"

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

  # Device counting covers the whole GPU. No recording can hold a second process,
  # so this has no recorded twin.
  @core @gpu @validation
  Scenario: The counters see work a separate process started first
    Given an MI300X running "./work fma 30" in another process
    When I run "diescope run --report out -- sleep 5"
    Then "Vector (FP32, int)" in "out/report.json" reads over 90%

  # The sampler child must sit on the GPU it measures, or it holds memory on another.
  # It needs two GPUs, so it has no recorded twin.
  @core @gpu @validation
  Scenario: The sampler child holds only the GPU it measures
    Given a VM with 2 MI300X GPUs
    When I run "diescope run --device 1 --report out -- sleep 5"
    Then KFD shows the sampler child holding memory on GPU 1 and none on GPU 0
