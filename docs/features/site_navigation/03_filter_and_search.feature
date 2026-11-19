Feature: Filter and Search
  As a reader with a question about some of the runs
  I want to narrow the list of every run by GPU, architecture, limiting unit, contributor or words
  So that I find the runs that answer it without paging through thousands

  # ============================================================================
  # FILTERS
  # ============================================================================

  @core @recorded
  Scenario: A GPU filter lists only that GPU's runs
    Given published runs: 12 on "NVIDIA RTX A5500" and 25 on "NVIDIA H100 PCIe"
    When a reader filters "/runs" by GPU "NVIDIA H100 PCIe"
    Then it lists 25 runs, each on "NVIDIA H100 PCIe"

  @core @recorded
  Scenario: A filter offers only the values present, each with its count
    Given published runs: 12 with "gpu.architecture" "Ampere" and 25 with "Hopper"
    When a reader opens "/runs"
    Then the architecture filter offers "Ampere (12)" and "Hopper (25)", and nothing else

  @core @recorded
  Scenario: Filters combine
    Given the "real" set
    And 25 published runs on "NVIDIA H100 PCIe" whose "results.limiting_unit" is "DRAM"
    When a reader filters "/runs" by architecture "Ampere" and limiting unit "DRAM"
    Then it lists 1 run, "burn copy 4"

  @core @recorded
  Scenario: Clearing the filters lists every run again
    Given the "real" set
    And a reader has filtered "/runs" by limiting unit "DRAM"
    When the reader clears the filters
    Then it lists 12 runs

  @core @recorded
  Scenario: A contributor filter lists only the runs that contributor submitted
    Given the "real" set: 9 runs submitted by "alice" and 3 by "bob"
    When a reader filters "/runs" by contributor "alice"
    Then it lists 9 runs, each submitted by "alice"

  # Counting an anonymous run under its submitter would name them.
  @core @recorded @privacy
  Scenario: A run submitted anonymously counts under no contributor
    Given 3 published runs submitted by "alice" and 1 submitted by "alice" anonymously
    When a reader opens "/runs"
    Then the contributor filter offers "alice (3)"
    And filtering by contributor "alice" lists 3 runs

  # ============================================================================
  # SEARCH
  # ============================================================================

  @core @recorded
  Scenario: Search finds runs that hold every word, in any case
    Given a published run of "python3 llama_bench.py --mode generate" on "NVIDIA L4"
    And another on "NVIDIA H100 PCIe"
    And a published run of "burn fma 4" on "NVIDIA L4"
    When a reader searches "/runs" for "Llama L4"
    Then it lists 1 run, "python3 llama_bench.py --mode generate" on "NVIDIA L4"

  # GPU names share prefixes: L4 and L40S, A10 and A100.
  @core @recorded
  Scenario: Search matches whole words
    Given published runs of "burn fma 4" on "NVIDIA L4" and on "NVIDIA L40S"
    When a reader searches "/runs" for "l4"
    Then it lists 1 run, on "NVIDIA L4"

  # Proposed
  @core @recorded
  Scenario: A search with no match says so
    Given the "real" set
    When a reader searches "/runs" for "mi300x"
    Then the page says 'No runs match "mi300x".'
    And it lists no run

  # ============================================================================
  # WITH SORT AND PAGES
  # ============================================================================

  @core @recorded
  Scenario: Filtering keeps the sort and goes back to page 1
    Given the "synthetic" set
    And a reader is on page 3 of "/runs", sorted by "Duration", longest first
    When the reader filters by architecture "Ampere"
    Then it shows page 1 of the Ampere runs, sorted by "Duration", longest first

  @core @recorded
  Scenario: A filtered, searched list's address reopens it as it was
    Given the "synthetic" set
    And a reader is on page 2 of "/runs", filtered by architecture "Ada" and searched for "train"
    When the reader opens a copy of the page's address
    Then it shows page 2 of the Ada runs that match "train"
