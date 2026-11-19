Feature: Home
  As a visitor to diescope.com
  I want the newest runs and every way into the data on the first page
  So that I can see what's been measured lately and go straight to my GPU or workload

  # ============================================================================
  # RECENT RUNS
  # ============================================================================

  @core @recorded
  Scenario: Home lists the 10 newest runs, newest first
    Given 12 published runs, created one a day from "2026-10-01" to "2026-10-12"
    When a reader opens "/"
    Then "Recent runs" lists 10 runs, dated "2026-10-12" down to "2026-10-03"
    # Proposed
    And the link "All 12 runs" opens "/runs"

  @core @recorded
  Scenario: A recent run's row reads as it does in every run list
    Given the run "burn int 4" from the "real" set
    When a reader opens "/"
    Then its row reads "2026-10-27", "NVIDIA RTX A5500", "burn int 4", "4.5 s", "88.2%", "88.5%", "Int/logic"
    And the row opens the run's page

  # ============================================================================
  # WAYS IN
  # ============================================================================

  @core @recorded
  Scenario: Home lists every GPU by name with its run count
    Given published runs: 22 on "NVIDIA L4", 12 on "NVIDIA RTX A5500" and 25 on "NVIDIA H100 PCIe"
    When a reader opens "/"
    Then "Hardware" lists "NVIDIA H100 PCIe · 25 runs", "NVIDIA L4 · 22 runs" and "NVIDIA RTX A5500 · 12 runs", in that order
    And "NVIDIA RTX A5500" opens "/hardware/nvidia-rtx-a5500"

  @core @recorded
  Scenario: Home lists the 10 workloads with the most runs
    Given 14 published workloads, the most run being "burn fma 4" with 9 runs on 2 GPUs
    When a reader opens "/"
    Then "Workloads" lists 10 workloads, most runs first, starting with "burn fma 4 · 2 GPUs · 9 runs"
    # Proposed
    And the link "All 14 workloads" opens "/workloads"

  @core @recorded
  Scenario: Workloads with the same number of runs list newest first
    Given the workloads "burn int 4" and "burn lds 4", each with 1 run
    And the run of "burn lds 4" is the newer
    When a reader opens "/"
    Then "Workloads" lists "burn lds 4" before "burn int 4"

  # ============================================================================
  # EMPTY
  # ============================================================================

  @core @recorded
  Scenario: Home with no published runs says so
    Given no published runs
    When a reader opens "/"
    # Proposed
    Then the page says "No runs yet."
    And it lists no run, no GPU and no workload
