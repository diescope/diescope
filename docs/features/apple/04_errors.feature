Feature: Errors on a Mac
  As a person running Diescope on a Mac
  I want each missing tool or bad option named before anything runs
  So that I can fix it without reading the source

  # Test: src/run/tests.rs, the_capture_length_and_start_have_limits.
  @core @recorded @error
  Scenario Outline: --capture-s takes 1 to 20
    When I run "diescope run --counters xctrace --capture-s <s> -- true"
    Then diescope exits with an error and writes no report
    And the error is "diescope: --capture-s takes 1 to 20, got <s>"

    Examples:
      | s   |
      | 0   |
      | 21  |

  # Test: src/run/tests.rs, the_capture_options_need_the_xctrace_counters.
  @core @recorded @error
  Scenario Outline: A capture option needs --counters xctrace
    When I run "diescope run <option> <value> -- true"
    Then diescope exits with an error and writes no report
    And the error is "diescope: <option> needs --counters xctrace"

    Examples:
      | option         | value |
      | --capture-s    | 5     |
      | --capture-at   | 2     |
      | --keep-capture | kept  |

  # Test: src/run/tests.rs, xctrace_is_refused_off_macos_naming_the_platform.
  @core @recorded @error
  Scenario: --counters xctrace off macOS says it is for Macs
    When I run "diescope run --counters xctrace -- true" on a machine that is not a Mac
    Then the error is "diescope: --counters xctrace reads Apple GPUs on macOS only"

  @core @gpu @error
  Scenario: A capture without full Xcode says what it needs
    Given a Mac with Apple silicon, the command line tools only and no full Xcode
    When I run "diescope run --counters xctrace -- sleep 1"
    Then diescope exits with an error and writes no report
    And the error starts "diescope: xctrace isn't available (xcode-select -p gives "
    And it ends "): chip counters on Apple need full Xcode"

  # Test: src/collect/apple/calibrate/tests.rs, no_swiftc_is_exit_2_with_one_line_and_no_folder.
  @core @recorded @error
  Scenario: The known-load check without swiftc exits 2
    Given no swiftc
    When the known-load check runs
    Then it exits 2 with one line naming swiftc and leaves no folder

  @core @gpu @error
  Scenario: A stop during the capture gives a report with no chip counters
    When I run "diescope run --counters xctrace --capture-s 10 --report out -- sleep 30" on a Mac with full Xcode
    And I send SIGINT 3 s later
    Then diescope exits 130
    And "out/report.json" has "stopped_by_signal" equal to 2 and "results.die_util_pct" equal to null

  @core @gpu @error
  Scenario: A --keep-capture folder that is not empty is refused first
    When I run "diescope run --counters xctrace --keep-capture <a folder with a file in it> -- true" on a Mac with full Xcode
    Then the error contains "the folder isn't empty"
    And the command did not start

  @core @gpu @error
  Scenario: A capture that fails with --keep-capture moves its files to that folder
    When xctrace is killed during a capture run with "--keep-capture kept"
    Then the error contains "xctrace's records are in kept"
    And "kept" holds "record.log" and "xctrace.log"

  @core @gpu @error
  Scenario: A probe that fails keeps its logs and names the folder
    When the counter profile probe fails on a Mac with full Xcode
    Then the error contains "the probe's records are in <cache folder>/xctrace-probe/<chip>/<unix s>"
