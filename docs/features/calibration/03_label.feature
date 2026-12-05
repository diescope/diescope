Feature: Calibration in Reports
  As a person reading a Diescope report
  I want each run to say whether its GPU's counters were checked
  So that I know how far to trust its numbers, and so does anyone I send it to

  # Every scenario runs "diescope run --report out -- true" on the fake device, with
  # XDG_DATA_HOME a temporary folder and the record named there, if any.

  # ============================================================================
  # THE NOTE
  # ============================================================================

  # A record for the fake device has gpu.name "Fake device (diescope test)", gpu.driver
  # null and gpu.unit_table "Ampere", so it fits the fake device's reports.

  @core @recorded @validation
  Scenario: A run with no record says its counters are unvalidated
    Given no calibration record
    When I run "diescope run --report out -- true" on the fake device
    Then the notes in "out/report.json" include "Calibration: unvalidated; record: none for this GPU, driver and unit table"

  @core @recorded @validation
  Scenario: A full record that passes FP32 and DRAM gives partial
    Given a full calibration record "a.json" for the fake device in which FP32 and DRAM pass
    When I run "diescope run --report out -- true" on the fake device
    Then the notes in "out/report.json" include "Calibration: partial; pass: FP32, DRAM; not calibrated: Tensor, Int/logic, Load/store, L2; record: a.json"

  @core @recorded @validation
  Scenario: A full record in which all six units pass gives validated
    Given a full calibration record "v.json" for the fake device in which every unit passes
    When I run "diescope run --report out -- true" on the fake device
    Then the notes in "out/report.json" include "Calibration: validated, L2 peak unconfirmed; pass: Tensor, FP32, Int/logic, Load/store, L2, DRAM; record: v.json"
    And "out/report.json" has "calibration.label" equal to "validated, L2 peak unconfirmed"

  # L1 has no calibration, so a record that lists no L1 verdict does not keep a record
  # from reading validated, and L1 is not named in the note.
  @core @recorded @validation
  Scenario: A record with no L1 verdict still reads validated
    Given a full calibration record "n.json" for the fake device in which every unit but L1 passes and L1 is not calibrated
    When I run "diescope run --report out -- true" on the fake device
    Then the calibration note begins "Calibration: validated"
    And the calibration note does not name L1

  @core @recorded @validation
  Scenario: A quick record never validates
    Given a quick calibration record "q.json" for the fake device in which FP32 and DRAM pass
    When I run "diescope run --report out -- true" on the fake device
    Then the notes in "out/report.json" include "Calibration: unvalidated; pass: FP32, DRAM; not calibrated: Tensor, Int/logic, Load/store, L2; record: q.json, quick"

  @core @recorded @validation
  Scenario: A full record in which no unit passed gives unvalidated
    Given a full calibration record "i.json" for the fake device in which FP32 and DRAM are inconclusive
    When I run "diescope run --report out -- true" on the fake device
    Then the notes in "out/report.json" include "Calibration: unvalidated; inconclusive: FP32, DRAM; not calibrated: Tensor, Int/logic, Load/store, L2; record: i.json"

  # The person sent the page has no other place to learn it.
  @core @recorded @cli
  Scenario: The note reaches the terminal and the view page
    Given a full calibration record "a.json" for the fake device in which FP32 and DRAM pass
    When I run "diescope run --report out -- true" on the fake device
    And I run "diescope view out --out page.html"
    Then stderr and "page.html" each show the note that begins "Calibration: partial; "

  # ============================================================================
  # WHICH RECORD FITS
  # ============================================================================

  @core @recorded @validation
  Scenario Outline: A record for another setup is passed over
    Given a full calibration record "x.json" for the fake device, except that <field> is <value>
    When I run "diescope run --report out -- true" on the fake device
    Then the notes in "out/report.json" include "Calibration: unvalidated; record: none for this GPU, driver and unit table"

    Examples:
      | field                    | value                                  |
      | gpu.name                 | "NVIDIA A10"                           |
      | gpu.driver               | "615.71.09"                            |
      | gpu.unit_table           | "Ada"                                  |
      | schema                   | 3                                      |
      | the FP32 entry's recipe  | a metric other than the report's FP32 |

  @core @recorded @validation
  Scenario: A full record wins over a newer quick one
    Given a full calibration record "full.json" dated "2026-11-01T10:00:00Z" for the fake device
    And a quick calibration record "quick.json" dated "2026-11-02T10:00:00Z" for the fake device
    When I run "diescope run --report out -- true" on the fake device
    Then the calibration note ends "record: full.json"

  @core @recorded @validation
  Scenario: Among full records the newest by its date wins, whatever its name
    Given a full calibration record "z-old.json" dated "2026-11-01T10:00:00Z" for the fake device
    And a full calibration record "a-new.json" dated "2026-11-02T10:00:00Z" for the fake device
    When I run "diescope run --report out -- true" on the fake device
    Then the calibration note ends "record: a-new.json"

  # ============================================================================
  # FILES IT WON'T READ
  # ============================================================================

  # The records folder can hold files someone else put there.
  @core @recorded @security
  Scenario Outline: run passes over a file in the records folder it shouldn't read
    Given the records folder holds <file>, otherwise a full record for the fake device
    When I run "diescope run --report out -- true" on the fake device
    Then the run's report is written
    And the notes in "out/report.json" include "Calibration: unvalidated; record: none for this GPU, driver and unit table"

    Examples:
      | file                                          |
      | "a.json", a symlink to a record               |
      | "a.json", a FIFO                              |
      | "a.json", 17 MB long                          |
      | "a.txt", a record without the .json extension |
      | "a.json", which isn't JSON                    |

  # ============================================================================
  # THE BLOCK IN REPORT.JSON
  # ============================================================================

  @core @recorded @validation
  Scenario: report.json names the label, the record and the method
    Given a full calibration record "a.json" for the fake device in which FP32 and DRAM pass
    When I run "diescope run --report out -- true" on the fake device
    Then "out/report.json" has "schema" equal to 2 and "method" equal to 1
    And "out/report.json" has "calibration.label" equal to "partial"
    And "out/report.json" has "calibration.record" equal to "a.json"
    And "out/report.json" has "calibration.method" equal to the record's "method"

  @core @recorded @validation
  Scenario: With no record the block has no record and no method
    Given no calibration record
    When I run "diescope run --report out -- true" on the fake device
    Then "out/report.json" has "calibration.label" equal to "unvalidated"
    And "calibration.record" and "calibration.method" are null
