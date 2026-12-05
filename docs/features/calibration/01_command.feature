Feature: Calibrating a GPU
  As a person measuring an NVIDIA GPU
  I want diescope calibrate to check each counter against work Diescope counts itself
  So that I know whether the numbers run reports for this GPU can be trusted

  # Recordings hold the loads of real runs, kept in src/calibrate/testdata/. On the fake
  # device, calibrate judges a recording's loads instead of launching kernels.

  # ============================================================================
  # VERDICTS
  # ============================================================================

  @core @recorded @validation
  Scenario: A run whose counters read their work passes and exits 0
    Given the recording "full_pass"
    When I run "diescope calibrate" on the fake device
    Then diescope exits 0
    And the report shows "FP32: pass" and "DRAM: pass"
    And the last line on stdout starts with "Calibration record: "

  # The recorded twin of this one is the scenario above.
  @core @gpu @validation
  Scenario: calibrate on a real GPU judges every unit it has a workload for
    When I run "diescope calibrate" on an NVIDIA GPU that nothing else is using
    Then each of "FP32" and "DRAM" has the verdict "pass", "fail" or "inconclusive"
    And diescope exits 0 when every judged unit passed, and 1 otherwise

  # A unit the recording has no loads for is named rather than left out.
  @core @recorded @validation
  Scenario: Units with no workload are listed as not calibrated
    Given the recording "full_pass"
    When I run "diescope calibrate" on the fake device
    Then the report shows "Tensor: not calibrated", "Int/logic: not calibrated",
      "Load/store: not calibrated" and "L2: not calibrated"

  # ============================================================================
  # FP32
  # ============================================================================

  @core @recorded @validation
  Scenario: FP32 must reach 90% at full load
    Given the recording "full_pass"
    When I run "diescope calibrate" on the fake device
    Then the report shows "FP32 ceiling: 97.7%; minimum: 90%"

  # A counter that reads high or low by a fixed share passes a ceiling and fails here.
  @core @recorded @validation
  Scenario: FP32 must read its work within the larger of 1% and 0.1 points at every load
    Given the recording "quick_fp32_fail"
    When I run "diescope calibrate" on the fake device
    Then "FP32" has the verdict "fail"
    And the report shows "FP32 at 46 SMs: 92.15%; work implies: 96.55%; tolerance: 0.97 points; clock: 2426 MHz"

  # Blocks that weren't running for part of the window leave the load lighter than the
  # work count says.
  @core @recorded @validation
  Scenario: FP32 is inconclusive when its blocks ran for under 99% of the work window
    Given the recording "full_inconclusive"
    When I run "diescope calibrate" on the fake device
    Then diescope exits 1
    And "FP32" has the verdict "inconclusive"
    And the report shows "FP32 block coverage at 142 SMs: 89.5%; minimum: 99%"

  # ============================================================================
  # DRAM
  # ============================================================================

  @core @recorded @validation
  Scenario: DRAM must reach 80% at full load
    Given the recording "full_pass"
    When I run "diescope calibrate" on the fake device
    Then the report shows "DRAM ceiling: 92.1%; minimum: 80%"

  # DRAM reads as a share of its peak, so the counter must scale with traffic.
  @core @recorded @validation
  Scenario: The peak DRAM implies must agree within 3% across loads
    Given the recording "full_pass"
    When I run "diescope calibrate" on the fake device
    Then the report shows "DRAM implied peak spread: 1.1% at 6251 MHz; maximum: 3%"

  # Idle gaps shrink the bytes and the counter's share together, so DRAM has no coverage
  # cutoff. full_pass's DRAM blocks covered 96.44% of the work window at full load.
  @core @recorded @validation
  Scenario: DRAM passes with block coverage under 99%
    Given the recording "full_pass"
    When I run "diescope calibrate" on the fake device
    Then "DRAM" has the verdict "pass"

  @core @recorded @validation
  Scenario: Counters that read while the GPU idled make DRAM inconclusive
    Given the recording "full_inconclusive"
    When I run "diescope calibrate" on the fake device
    Then "DRAM" has the verdict "inconclusive"
    And the report shows "DRAM counter window at 142 SMs: 0.15% longer than the work window; maximum: 0.1%"

  # ============================================================================
  # QUICK
  # ============================================================================

  # A quick run is for checking the setup, and must never stand in for a calibration.
  @core @recorded @cli
  Scenario: --quick says it is not a calibration
    Given the recording "quick_fp32_fail"
    When I run "diescope calibrate --quick" on the fake device
    Then the report shows "Calibration mode: quick; eligible for validation: false"
    And the record has "quick" equal to true
