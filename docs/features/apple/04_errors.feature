Feature: Errors on a Mac
  As a person running Diescope on a Mac
  I want each bad option or missing tool named, before the command runs where it can be
  So that I can fix it without reading the source

  # ============================================================================
  # THE CAPTURE FLAGS AND THE PROBE
  # ============================================================================

  @core @recorded @error
  Scenario Outline: --capture-s takes 1 to 20
    When I run "diescope run --counters xctrace --capture-s <s> -- true"
    Then diescope exits with an error and writes no report
    And the error is "diescope: --capture-s takes 1 to 20, got <s>"

    Examples:
      | s  |
      | 0  |
      | 21 |
      | -1 |

  @core @recorded @error
  Scenario: --capture-s takes whole seconds
    When I run "diescope run --counters xctrace --capture-s 2.5 -- true"
    Then diescope exits with an error and writes no report
    And the error starts "diescope: invalid value '2.5' for '--capture-s <S>'"

  @core @recorded @error
  Scenario Outline: --capture-at takes finite seconds greater than zero
    When I run "diescope run --counters xctrace --capture-at <s> -- true"
    Then diescope exits with an error and writes no report
    And the error is "diescope: --capture-at takes seconds above 0, got <s>"

    Examples:
      | s  |
      | 0  |
      | -2 |
      | inf |

  @core @recorded @error
  Scenario Outline: A capture flag needs --counters xctrace
    When I run "diescope run <flag> <value> -- true"
    Then diescope exits with an error and writes no report
    And the error is "diescope: <flag> needs --counters xctrace"

    Examples:
      | flag           | value |
      | --capture-s    | 5     |
      | --capture-at   | 2     |
      | --keep-capture | kept  |

  @core @recorded @error
  Scenario: --counters xctrace off macOS says it is for Macs
    When I run "diescope run --counters xctrace -- true" on a machine that is not a Mac
    Then diescope exits with an error and writes no report
    And the error is "diescope: --counters xctrace reads Apple GPUs on macOS only"

  @core @gpu @error
  Scenario: A --keep-capture folder that is not empty is refused first
    When I run "diescope run --counters xctrace --keep-capture kept -- true" on a Mac with full Xcode, with a file in "kept"
    Then the error is "diescope: --keep-capture kept: the folder isn't empty"
    And the command did not start

  # ============================================================================
  # THE MAC AND ITS TOOLS
  # ============================================================================

  @core @gpu @error
  Scenario: A capture without full Xcode says what it needs
    Given a Mac with Apple silicon, the command line tools only and no full Xcode
    When I run "diescope run --counters xctrace -- sleep 1"
    Then diescope exits with an error and writes no report
    And the error starts "diescope: xctrace isn't available (xcode-select -p gives "
    And it ends "): chip counters on Apple need full Xcode"

  # Proposed: the message's wording.
  @core @recorded @validation
  Scenario: The first capture on a chip finds its counter profile once and caches it
    Given an empty cache folder and recorded probes of each candidate counter profile
    When two captures run on the same chip, GPU core count, macOS and xctrace
    Then the first says "diescope: counter profile probe: Apple M4 Max, <xctrace>"
    And records 1 s with each candidate profile beside a brief GPU load
    And keeps, of the candidates that give F32 Utilization, the one with the most of F32, F16,
      Integer and Conditional, Integer and Complex and L1 Cache Utilization, then the fewest
      counters in all, then the first in candidate order
    And "<cache folder>/diescope/xctrace-profiles.json" holds that profile
    And the second capture runs no probe and says nothing about the profile

  # Proposed: the wording after the last ";".
  @core @gpu @error
  Scenario: A probe that finds no counter profile names what each one gave
    When the first capture on a chip finds no counter profile that gives F32 Utilization
    Then diescope exits with an error and writes no report
    And the error starts "diescope: no counter profile on Apple M4 Max gives F32 Utilization (tried "
    And it ends "; retained probe records: <folder>"

  @core @recorded @error
  Scenario: A Mac has one GPU, numbered 0
    When I run "diescope run --device 1 -- true" on a recorded Mac
    Then diescope exits with an error and writes no report
    And the error is "diescope: no GPU 1 here; GPUs are numbered 0 to 0"

  # Proposed: the message's wording.
  @core @gpu @error
  Scenario: A capture that fails with --keep-capture moves its files to that folder
    When xctrace is killed during a capture run with "--keep-capture kept" on a Mac with full Xcode
    Then the error contains "retained xctrace records: kept"
    And "kept" holds "record.log" and "xctrace.log"

  # ============================================================================
  # AFTER THE COMMAND
  # ============================================================================

  @core @recorded @error
  Scenario: A Mac whose GPU residency reads zero throughout writes no report
    When a recorded Mac run whose IOReport GPUPH residency is zero in every interval ends
    Then diescope exits 3 and writes no report
    And the error is "diescope: GPU-Util couldn't be read, so no report was written: IOReport's GPUPH residency was zero in every interval"

  # Proposed: "retained xctrace records: kept", as for every failed capture.
  @core @recorded @error
  Scenario: A capture with no usable samples within the run writes no report
    Given a recorded capture with no usable samples within the run
    When I run "diescope run --counters xctrace --keep-capture kept --report out -- <recorded command>"
    Then diescope exits 3 and leaves no "out"
    And the error starts "diescope: chip counters stopped during the run, so DIE-Util can't be measured and no report was written: "
    And it contains "retained xctrace records: kept"
    And it ends "the xctrace capture gave no samples within the run"

  @core @recorded @error
  Scenario: A command that ends while xctrace is starting writes no report
    Given a recorded capture whose xctrace takes 5.6 s to start
    When I run "diescope run --counters xctrace --capture-at 1 --report out -- sleep 3"
    Then diescope exits 3 and leaves no "out"
    And the error starts "diescope: chip counters stopped during the run, so DIE-Util can't be measured and no report was written: the command ended while xctrace was starting; its end was seen "
    And it ends " s into the run, up to N s after it came"

  @core @recorded @error
  Scenario: A command that ends before the capture is due writes no report
    Given a recorded command that ends after exactly 1.0 s
    When I run "diescope run --counters xctrace --capture-at 5 --report out -- <recorded command>"
    Then no capture starts
    And diescope exits 3 and leaves no "out"
    And the error is "diescope: the xctrace capture was due 5 s into the run, and the command ended at 1.0 s before it started, so there's no DIE-Util"
