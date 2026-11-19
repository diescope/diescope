Feature: Run Lists
  As a reader looking for runs
  I want every list of runs to show the same columns and sort and page the same way
  So that what I learn on one page works on all of them

  # ============================================================================
  # COLUMNS
  # ============================================================================

  @core @recorded
  Scenario: The list of every run shows seven columns
    Given the "real" set
    When a reader opens "/runs"
    Then the columns are "Date", "GPU", "Workload", "Duration", "GPU-Util", "DIE-Util", "Limiting unit"

  @core @recorded
  Scenario: A hardware page drops the GPU column
    Given the "real" set
    When a reader opens "/hardware/nvidia-rtx-a5500"
    Then the columns leave out "GPU"

  @core @recorded
  Scenario: A workload page drops the Workload column
    Given the "real" set
    When a reader opens the workload page of "burn int 4"
    Then the columns leave out "Workload"

  # Proposed
  @core @recorded @validation
  Scenario: A partial run says so beside its DIE-Util
    Given a published run whose "results.chip_coverage" is 0.62 and "results.die_util_pct" 41.3
    When a reader opens "/runs"
    Then its DIE-Util reads "41.3%", marked "Partial"

  @core @recorded
  Scenario: A row opens its run, and its GPU and workload open their pages
    Given the run "burn int 4" from the "real" set
    When a reader opens "/runs"
    Then its row opens "/r/<run>" for that run
    And its "NVIDIA RTX A5500" opens "/hardware/nvidia-rtx-a5500"
    And its "burn int 4" opens the workload page of "burn int 4"

  # A command is whatever the contributor typed.
  @core @recorded @security
  Scenario: A command that holds markup shows as text
    Given a published run whose "command" is ["burn", "<img src=x onerror=alert(1)>"]
    When a reader opens "/runs"
    Then its Workload reads "burn <img src=x onerror=alert(1)>"
    And the page holds no element the command wrote

  # ============================================================================
  # ORDER
  # ============================================================================

  @core @recorded
  Scenario: Runs list newest first
    Given the "real" set
    When a reader opens "/runs"
    Then each row's "created_unix_s" is no later than the row above's

  @core @recorded
  Scenario Outline: Date, GPU, Workload and Duration sort either way
    Given the "real" set
    When a reader sorts "/runs" by "<column>", <direction>
    Then the first row is "<first>"

    Examples:
      | column   | direction      | first       |
      | Date     | oldest first   | burn fma 4  |
      | Workload | A to Z         | burn copy 4 |
      | Workload | Z to A         | burn wmma 4 |
      | Duration | longest first  | burn int 4  |
      | Duration | shortest first | burn fma 2  |

  # A low DIE-Util says how well software fits a chip, not that the chip is worse.
  @core @recorded
  Scenario: Results don't sort
    Given the "real" set
    When a reader opens "/runs"
    Then "GPU-Util", "DIE-Util" and "Limiting unit" offer no sort

  @core @recorded
  Scenario: Equal values list newest first
    Given two published runs of "burn fma 4"
    When a reader sorts "/runs" by "Workload", A to Z
    Then the newer of the two lists first

  # ============================================================================
  # PAGES
  # ============================================================================

  # Proposed
  @core @recorded
  Scenario: A long list shows 50 runs a page
    Given 120 published runs
    When a reader opens page 3 of "/runs"
    Then it lists runs 101 to 120
    And it links to pages 1 and 2 and to the previous page, and marks page 3 as the current one

  @core @recorded
  Scenario: A list's address reopens it as it was
    Given the "synthetic" set
    And a reader is on page 4 of "/runs", sorted by "Duration", longest first
    When the reader opens a copy of the page's address
    Then it shows page 4, sorted by "Duration", longest first

  @core @recorded
  Scenario: Changing the sort goes back to page 1
    Given the "synthetic" set
    And a reader is on page 4 of "/runs"
    When the reader sorts by "Duration", longest first
    Then it shows page 1
