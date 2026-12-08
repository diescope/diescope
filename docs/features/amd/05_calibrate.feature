Feature: Calibrating an MI300X
  As a person with an AMD Instinct MI300X
  I want diescope calibrate to check each unit against work its own kernels count
  So that a run on the MI300X can say whether its counters are validated

  # The versions are the ones recorded on the 2026-12-05 session: ROCm 7.2.4,
  # rocprofiler-sdk 1.1.0, amd-smi 26.2.2 and libamdhip64.so.7. Every recorded MI300X was
  # an SR-IOV virtual function in a VM, so the @gpu scenarios pass --allow-vm. The
  # recording "mi300x_full" is the second of that session's three runs.

  # ============================================================================
  # CALIBRATE ON AN MI300X
  # ============================================================================

  @core @gpu @validation
  Scenario: calibrate on an MI300X judges every unit
    Given an MI300X in SPX mode with ROCm 7.2.4, rocprofiler-sdk 1.1.0 and amd-smi 26.2.2
    When I run "diescope calibrate --allow-vm --allow-no-fan"
    Then calibrate writes a record whose "gpu.unit_table" is "gfx942"
    And "Matrix", "Vector (FP32, int)", "L2", "LDS" and "HBM" each have a verdict
    And no verdict is "not calibrated"

  # The three runs read Vector 100.07, 100.11 and 100.07%, LDS 97.63, 97.68 and 97.46%,
  # and HBM 74.56, 72.77 and 72.76%. The recording is the second run.
  @core @recorded @validation
  Scenario: Vector, LDS and HBM pass on the recorded run
    Given the recording "mi300x_full"
    When I run "diescope calibrate" on the fake device
    Then diescope exits 1
    And the report shows "Vector (FP32, int): pass 100.1% (ceiling 95, set from the run; peak unconfirmed)"
    And the report shows "LDS: pass"
    And the report shows "HBM: pass 72.8% (ceiling 70, set from the run; peak unconfirmed)"
    And the report header is "Calibration mode: full; eligible for validation: true; Vector (FP32, int), HBM peak unconfirmed"

  # Matrix keeps its starting row: the blocks of a load at fewer CUs ran for under 99% of
  # the work window on all three runs, so no verdict can be given.
  @core @recorded @validation
  Scenario: Matrix is inconclusive when its blocks cover under 99% of the window
    Given the recording "mi300x_full"
    When I run "diescope calibrate" on the fake device
    Then the report shows "Matrix: inconclusive"
    And the report shows "Matrix block coverage at 304 CUs: 97.1%; minimum: 99%"
    And the report shows "Matrix block coverage at 152 CUs: 98.1%; minimum: 99%"
    And the report shows "Matrix block coverage at 76 CUs: 98.9%; minimum: 99%"

  # L2 keeps its starting row: the load read 43.7% against a ceiling of 60.
  @core @recorded @validation
  Scenario: L2 fails below its starting ceiling
    Given the recording "mi300x_full"
    When I run "diescope calibrate" on the fake device
    Then the report shows "L2: fail 43.7%"
    And the report shows "L2 ceiling: 43.7%; minimum: 60%"

  # ============================================================================
  # THE RECORD LABEL
  # ============================================================================

  @core @recorded @validation
  Scenario: The record of the recorded run reads partial
    Given the recording "mi300x_full" written as a calibration record "m.json"
    When the calib-copy recording is written as a report folder "out"
    Then the calibration note in "out/report.json" starts "Calibration: partial; pass: Vector (FP32, int), LDS, HBM; fail: L2; inconclusive: Matrix;"

  @core @recorded @validation
  Scenario: A record in which every unit passed reads validated with the unconfirmed peaks
    Given a full calibration record "m.json" for an MI300X in which every unit passed
    When the calib-copy recording is written as a report folder "out"
    Then the calibration note in "out/report.json" starts "Calibration: validated, Vector (FP32, int), L2, HBM peak unconfirmed;"
    And the calibration note ends "record: m.json"

  # ============================================================================
  # REFUSALS
  # ============================================================================

  # A layout read at the wrong offsets gives wrong numbers, not an error.
  @core @recorded @error
  Scenario Outline: calibrate refuses a rocprofiler-sdk other than 1.1.0
    Given rocprofiler-sdk reports version <version>
    When I run "diescope calibrate" on an MI300X
    Then diescope exits with an error and writes no record
    And the error is "diescope: rocprofiler-sdk <version> isn't supported; checked: 1.1.0"

    Examples:
      | version |
      | 1.0.0   |
      | 1.2.0   |

  # The shipped code object is built for gfx942 alone.
  @core @recorded @error
  Scenario: calibrate refuses an AMD GPU that isn't gfx942
    Given an AMD GPU that rocprofiler-sdk names "gfx90a"
    When I run "diescope calibrate"
    Then diescope exits with an error and writes no record
    And the error is "diescope: calibrate has no workloads for gfx90a; on AMD it runs on gfx942"

  # The fake device is not in a VM, so this has no recorded twin.
  @core @gpu @error
  Scenario: calibrate refuses an MI300X virtual function without --allow-vm
    Given an MI300X in SPX mode with ROCm 7.2.4, rocprofiler-sdk 1.1.0 and amd-smi 26.2.2
    When I run "diescope calibrate"
    Then diescope exits with an error and writes no record
    And the error starts "diescope: this GPU runs in a VM"

  # ============================================================================
  # BEFORE A RECORD EXISTS
  # ============================================================================

  @core @recorded @validation
  Scenario: A run on an MI300X with no record reads unvalidated
    Given no calibration record for an MI300X
    When the calib-copy recording is written as a report folder "out"
    Then the notes in "out/report.json" include "Calibration: unvalidated; record: none for this GPU, driver and unit table"
