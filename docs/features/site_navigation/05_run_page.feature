Feature: Run Page
  As a reader who found a run
  I want its own page at an address that never changes, with its files beside it
  So that I can read it, link to it, and check its numbers myself

  # ============================================================================
  # THE PAGE
  # ============================================================================

  @core @recorded
  Scenario: A run's page shows what diescope view shows for it
    Given the run "burn int 4" from the "real" set
    When a reader opens "/r/cbf466e5976e"
    Then the page is headed "burn int 4 on NVIDIA RTX A5500"
    And it shows "ran 4.5 s on NVIDIA RTX A5500 (GA102)"
    And it shows "GPU-Util (nvidia-smi)" at "88.2%" and "DIE-Util (diescope)" at "88.5%"
    And it shows the run's chart and its 2 notes, as "diescope view" draws them

  @core @recorded
  Scenario: A run's page sits under a trail back to its GPU and workload
    Given the run "burn int 4" from the "real" set
    When a reader opens "/r/cbf466e5976e"
    Then the trail reads "Diescope / NVIDIA RTX A5500 / burn int 4"
    And its parts open "/", "/hardware/nvidia-rtx-a5500" and "/workloads/burn-int-4-f1ae74bb"

  # Contributed runs are untrusted, and a run's page holds the most of their text.
  @core @recorded @security
  Scenario: A run's page runs no script
    Given the "real" set
    When a reader opens any run's page
    Then the page holds no "script" element and no event handler attribute
    And its Content-Security-Policy is "default-src 'none'; style-src 'unsafe-inline'; form-action 'none'; base-uri 'none'"

  # ============================================================================
  # SUBMITTER
  # ============================================================================

  # Proposed
  @core @recorded
  Scenario: A run's page names who submitted it
    Given the run "burn int 4" from the "real" set, submitted by "alice"
    When a reader opens "/r/cbf466e5976e"
    Then it reads "Submitted by @alice"
    And "@alice" opens "https://github.com/alice"

  # Proposed
  @core @recorded @privacy
  Scenario: A run submitted anonymously names no one
    Given the run "burn int 4" from the "real" set, submitted by "alice" anonymously
    When a reader opens "/r/cbf466e5976e"
    Then it reads "Submitted anonymously"

  # A login can leak through a page, a filter count, or the data a list sorts from.
  @core @recorded @privacy
  Scenario: The site serves an anonymous submitter's login nowhere
    Given the run "burn int 4" from the "real" set, submitted by "alice" anonymously
    And no other published run submitted by "alice"
    When a reader fetches every page and file the site serves
    Then none of them holds "alice"

  # ============================================================================
  # ADDRESSES
  # ============================================================================

  # Proposed
  @core @recorded
  Scenario: A run's address comes from its report.json
    Given the run "burn int 4" from the "real" set
    When a reader opens "/runs"
    Then its row opens "/r/cbf466e5976e"
    And "cbf466e5976e" is the first 12 hex digits of the SHA-256 of its "report.json"

  @core @recorded @validation
  Scenario: A report folder published twice is one run
    Given the report folder of "burn int 4" published twice
    When a reader opens "/runs"
    Then it lists "burn int 4" once, at "/r/cbf466e5976e"

  @core @recorded @compat
  Scenario: Adding runs changes no address
    Given the "real" set, each run at its address
    When the "synthetic" set is published beside it
    Then every run of the "real" set keeps its address

  # ============================================================================
  # FILES
  # ============================================================================

  @core @recorded
  Scenario Outline: A run's files download from beside its page
    Given the run "burn int 4" from the "real" set
    When a reader opens "/r/cbf466e5976e/<file>"
    Then the download is the run's "<file>", byte for byte

    Examples:
      | file         |
      | report.json  |
      | samples.csv  |
      | gpu_util.csv |
