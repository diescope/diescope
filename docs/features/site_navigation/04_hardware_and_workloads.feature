Feature: Hardware and Workload Pages
  As a reader who knows the GPU or the command I care about
  I want a page for one GPU model and a page for one command
  So that I compare one thing at a time

  # ============================================================================
  # HARDWARE
  # ============================================================================

  @core @recorded
  Scenario: A hardware page names the GPU and its architecture, chip and run count
    Given the "real" set
    When a reader opens "/hardware/nvidia-rtx-a5500"
    Then the page is headed "NVIDIA RTX A5500"
    And under it reads "Ampere · GA102 · 12 runs"

  @core @recorded
  Scenario: A hardware page lists only that GPU's runs, newest first
    Given the "real" set
    And 25 published runs on "NVIDIA H100 PCIe"
    When a reader opens "/hardware/nvidia-rtx-a5500"
    Then it lists the 12 runs of the "real" set, newest first

  @core @recorded
  Scenario Outline: A GPU's address is its name in lowercase with dashes
    Given a published run whose "gpu.name" is "<name>"
    When a reader opens "/"
    Then "<name>" opens "<address>"

    Examples:
      | name                                         | address                                                |
      | NVIDIA RTX A5500                             | /hardware/nvidia-rtx-a5500                             |
      | NVIDIA A100-SXM4-40GB                        | /hardware/nvidia-a100-sxm4-40gb                        |
      | NVIDIA GeForce RTX 5070 Ti Laptop GPU        | /hardware/nvidia-geforce-rtx-5070-ti-laptop-gpu        |
      | NVIDIA RTX PRO 6000 Blackwell Server Edition | /hardware/nvidia-rtx-pro-6000-blackwell-server-edition |

  # ============================================================================
  # WORKLOADS
  # ============================================================================

  @core @recorded
  Scenario: A workload page is headed by its command, with its GPU and run counts
    Given published runs of "burn fma 4": 3 on "NVIDIA RTX A5500" and 1 on "NVIDIA L4"
    When a reader opens "/workloads/burn-fma-4-55b1ee24"
    Then the page is headed "burn fma 4"
    And under it reads "2 GPUs · 4 runs"

  @core @recorded
  Scenario: Only runs of exactly the same command share a workload
    Given published runs of "burn fma 4" and "burn fma 2"
    When a reader opens "/workloads"
    Then it lists "burn fma 4" and "burn fma 2" as two workloads

  # Proposed
  @core @recorded
  Scenario Outline: A workload's address is its words and a hash of its arguments
    Given a published run whose "command" is <command>
    When a reader opens "/workloads"
    Then the workload opens "<address>"

    Examples:
      | command                                             | address                                                  |
      | ["burn", "fma", "4"]                                | /workloads/burn-fma-4-55b1ee24                           |
      | ["burn", "int", "4"]                                | /workloads/burn-int-4-f1ae74bb                           |
      | ["python3", "llama_bench.py", "--mode", "generate"] | /workloads/python3-llama-bench-py-mode-generate-90bbe204 |

  # ============================================================================
  # EVERY WORKLOAD
  # ============================================================================

  @core @recorded
  Scenario: The list of workloads shows each one's GPUs, runs and newest run
    Given the "real" set
    When a reader opens "/workloads"
    Then the columns are "Workload", "GPUs", "Runs", "Latest"
    And the row of "burn fma 4" reads "burn fma 4", "1", "3", "2026-10-27"

  @core @recorded
  Scenario: Workloads list most runs first, and sort and page as run lists do
    Given the "synthetic" set
    When a reader opens "/workloads"
    Then each row's run count is no more than the row above's
    And it shows 50 workloads a page
