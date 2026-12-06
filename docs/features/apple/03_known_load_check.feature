Feature: The Mac Known-Load Check
  As a person who reads DIE-Util on a Mac
  I want diescope calibrate to check the FP32 counter against a load that counts its own work
  So that I know whether that counter reads right on my chip

  # The check judges report folders and the load's printed lines. Recorded scenarios judge
  # folders kept in src/testdata/, so they need no Mac; "Test:" names the unit test.

  @core @gpu @validation
  Scenario: calibrate on a Mac runs the load and writes its record
    When I run "diescope calibrate --out cal" on a Mac with full Xcode and swiftc
    Then "cal" holds a report folder for each case, the load's output and a copy of the record
    And the record holds the swiftc version

  # ============================================================================
  # FP32
  # ============================================================================

  # Test: src/collect/apple/calibrate/tests.rs, full_duty_passes_on_the_recorded_run and
  # full_duty_fails_when_fp32_is_off.
  @core @recorded @validation
  Scenario: FP32 at full duty passes within the larger of 1.5 points and 5%
    Given a recorded full-duty report folder and load output
    When the known-load check judges them
    Then the full-duty FP32 check passes
    And the check holds the expected and the read FP32 and the bound

  # Test: src/collect/apple/calibrate/tests.rs, full_duty_cannot_be_checked_without_three_seconds_or_a_number.
  @core @recorded @validation
  Scenario: FP32 needs three whole seconds of the load inside the kept bins
    Given a full-duty run with fewer than three judged seconds
    When the known-load check judges it
    Then the FP32 check cannot be made

  # ============================================================================
  # THE STEP AND IDLE
  # ============================================================================

  # Test: src/collect/apple/calibrate/tests.rs, a_clean_step_passes_both and
  # the_edge_is_one_bin_either_way.
  @core @recorded @validation
  Scenario: The first busy bin starts within one bin of the load's step
    Given a recorded step report folder and load output
    When the known-load check judges them
    Then the edge check passes

  # Test: src/collect/apple/calibrate/tests.rs, a_noisy_or_powered_idle_fails and
  # a_counter_bin_powered_all_through_is_not_idle.
  @core @recorded @validation
  Scenario: The GPU reads idle before the step
    Given a recorded step report folder and load output
    When the known-load check judges them
    Then the idle check passes with the GPU powered under 5% of each interval
    And FP32 under 0.1% in every counter bin before the step

  # Test: src/collect/apple/calibrate/tests.rs, without_counter_bins_before_the_step_idle_is_checked_on_ioreport_alone.
  @core @recorded @validation
  Scenario: Without counter bins before the step, idle is checked on IOReport alone
    Given a step report folder with its counter bins before the step removed
    When the known-load check judges it
    Then the idle check judges the IOReport intervals

  # ============================================================================
  # HALF DUTY
  # ============================================================================

  # Test: src/collect/apple/calibrate/tests.rs, half_duty_is_reported_and_never_gates and
  # a_half_run_with_no_covered_whole_second_is_reported_absent.
  @core @recorded @validation
  Scenario: Half duty is reported, not judged
    Given a recorded half-duty report folder and load output
    When the known-load check judges them
    Then the half-duty entry is reported with its reading, or says "no reading: N whole seconds of the load covered by kept bins, 3 needed"
    And it does not change the check's exit status

  # Test: src/collect/apple/calibrate/tests.rs, a_half_duty_run_that_fails_or_cannot_be_read_leaves_no_record.
  @core @recorded @validation
  Scenario: A failed half-duty run leaves no record
    Given the full-duty and step runs passed and the half-duty run failed
    When the known-load check judges them
    Then the check exits 2 and no record is written

  # ============================================================================
  # THE EXTERNAL MEMORY UNIT
  # ============================================================================

  # Test: src/collect/apple/calibrate/tests.rs, memory_passes_when_the_implied_peaks_agree_and_the_share_is_over_80,
  # memory_fails_when_the_implied_peaks_spread_over_3_percent and
  # memory_fails_under_80_percent_of_the_published_peak.
  @core @recorded @validation
  Scenario Outline: The memory unit needs one implied peak and 80% of the published peak
    Given two copy loads whose implied peaks differ by <spread> and read <share> of the published peak
    When the known-load check judges them
    Then the memory check <result>

    Examples:
      | spread | share | result |
      | under 3% | over 80% | passes |
      | over 3%  | over 80% | fails  |
      | under 3% | under 80% | fails |

  # Test: src/collect/apple/calibrate/tests.rs, a_chip_without_a_memory_unit_runs_three_cases
  # and a_chip_with_a_memory_unit_runs_five_cases_and_judges_the_memory.
  @core @recorded @validation
  Scenario: A chip whose table has no memory unit runs no copy load
    Given a full-duty report that names no memory unit
    When the known-load check runs
    Then it runs three cases, not five

  # Test: src/collect/apple/calibrate/tests.rs, a_copy_run_that_fails_or_cannot_be_read_leaves_no_record.
  @core @recorded @validation
  Scenario: A failed copy run leaves no record
    Given the FMA runs passed and a copy run failed
    When the known-load check judges them
    Then the check exits 2 and no record is written

  # ============================================================================
  # THE RECORD
  # ============================================================================

  # Test: src/calibrate/tests.rs, a_replayed_mac_check_writes_its_record_where_a_later_run_reads_it.
  @core @recorded @validation
  Scenario: The record is schema 7 and says the check does not establish peak throughput
    Given a folder of recorded Mac runs
    When "diescope calibrate --out cal" replays them on the fake device
    Then the record has "schema" equal to 7 and "known_load.establishes_peak" equal to false
    And each unit entry passes with "peak_unconfirmed" true

  # Test: src/calibrate/lookup/tests.rs, a_recorded_mac_calibration_reads_validated_with_the_peak_unconfirmed.
  @core @recorded @validation
  Scenario: run reads the record through the lookup
    Given a folder holding the record the Mac check wrote
    When the lookup reads the folder for a report on that chip
    Then the report's calibration reads "validated" with the peak unconfirmed
