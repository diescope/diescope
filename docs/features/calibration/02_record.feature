Feature: Calibration Record
  As a person who has calibrated a GPU
  I want calibrate to keep its result in a file that run can find
  So that every later run on that GPU says whether its counters were checked

  # ============================================================================
  # WHERE IT GOES
  # ============================================================================

  @core @recorded @cli
  Scenario: The record goes to the data folder by default
    Given "XDG_DATA_HOME" is a temporary folder
    And the recording "full_pass"
    When I run "diescope calibrate" on the fake device
    Then one file is written in "$XDG_DATA_HOME/diescope/calibrations"
    And the last line on stdout is "Calibration record: " followed by its path

  @core @recorded @cli
  Scenario: Without XDG_DATA_HOME the record goes under HOME
    Given "XDG_DATA_HOME" is unset and "HOME" is a temporary folder
    And the recording "full_pass"
    When I run "diescope calibrate" on the fake device
    Then one file is written in "$HOME/.local/share/diescope/calibrations"

  @core @recorded @cli
  Scenario: --out names the record
    Given the recording "full_pass"
    When I run "diescope calibrate --out cal.json" on the fake device
    Then the record is written to "cal.json"
    And nothing is written in the data folder

  # A second run on the same GPU, driver and table replaces the first, so run never has
  # two records to choose between for one setup.
  @core @recorded @cli
  Scenario: A second run replaces the first record for the same GPU
    Given "XDG_DATA_HOME" is a temporary folder
    And the recording "full_pass"
    When I run "diescope calibrate" on the fake device twice
    Then "$XDG_DATA_HOME/diescope/calibrations" holds one file

  # ============================================================================
  # WHAT IT HOLDS
  # ============================================================================

  @core @recorded @validation
  Scenario: The record names what it calibrated
    Given the recording "full_pass"
    When I run "diescope calibrate --out cal.json" on the fake device
    Then "cal.json" has "kind" equal to "calibration" and "schema" equal to 7
    And "gpu.name" is "Fake device (diescope test)" and "gpu.driver" is null
    And "gpu.unit_table" is "Ampere"
    And "quick" is false

  # run matches a record to a report unit by unit, so each one carries how it was read.
  @core @recorded @validation
  Scenario: The record holds every unit with its recipe and verdict
    Given the recording "full_pass"
    When I run "diescope calibrate --out cal.json" on the fake device
    Then "cal.json" has one entry in "units" for each unit of the Ampere table
    And each entry has "recipe", "verdict", "ceiling_pct" and "reasons"
    And the "FP32" entry has "verdict" equal to "pass" and "ceiling_pct" equal to 97.7 within 0.05

  # A reader should be able to check a verdict from the record alone.
  @core @recorded @validation
  Scenario: The record keeps every load's numbers
    Given the recording "full_pass"
    When I run "diescope calibrate --out cal.json" on the fake device
    Then the "FP32" entry has a load at 72, 36, 18 and 1 SMs
    And each load has the counter's reading, the reading its work implies, and the clock

  # ============================================================================
  # SAFE TO READ
  # ============================================================================

  # run reads the record while another calibrate may be writing it.
  @core @recorded @validation
  Scenario: The record is written whole or not at all
    Given the folder "cal" holds the record "cal/cal.json" from an earlier run
    And the recording "full_inconclusive"
    When I run "diescope calibrate --out cal/cal.json" on the fake device
    Then "cal/cal.json" is the new record, whole, with "FP32" inconclusive
    And "cal" holds no file but "cal.json"

  @core @recorded @error
  Scenario: calibrate says when HOME and XDG_DATA_HOME are both unset
    Given neither "XDG_DATA_HOME" nor "HOME" is set
    And the recording "full_pass"
    When I run "diescope calibrate" on the fake device
    Then diescope exits with an error and writes no record
    And the error is "diescope: no folder for the record: HOME and XDG_DATA_HOME are unset, and --out isn't given"
