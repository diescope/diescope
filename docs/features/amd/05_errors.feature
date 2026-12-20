Feature: Errors on an MI300X
  As a person with an AMD GPU
  I want each unsupported GPU, mode or reading named before anything runs
  So that I don't read a number from a table made for another chip

  # ============================================================================
  # GPUS WITHOUT A TABLE
  # ============================================================================

  # The table's counts and peaks are the MI300X's. Another gfx942 part has others.
  @core @recorded @error
  Scenario Outline: run refuses an AMD GPU that isn't an MI300X
    Given amd-smi lists GPU 0 as "<name>" on "<arch>"
    When I run "diescope run -- true"
    Then diescope exits 2 and writes no report
    And the error is "diescope: no AMD counter table for <name>; table: MI300X"

    Examples:
      | name                | arch    |
      | AMD Instinct MI300A | gfx942  |
      | AMD Instinct MI325X | gfx942  |
      | AMD Radeon RX 7900  | gfx1100 |

  # The name alone could be a rename. The MI300X's PCI device IDs are 0x74a1 (the
  # GPU) and 0x74b5 (its SR-IOV virtual function).
  @core @recorded @error
  Scenario: run refuses a GPU named MI300X with another PCI device ID
    Given amd-smi lists GPU 0 as "AMD Instinct MI300X" on "gfx942" with PCI device ID 0x74a2
    When I run "diescope run -- true"
    Then diescope exits 2 and writes no report
    And the error is "diescope: no AMD counter table for AMD Instinct MI300X; PCI device ID: 0x74a2; table: 0x74a1, 0x74b5"

  @core @recorded @error
  Scenario: run refuses an MI300X whose PCI device ID amd-smi can't read
    Given amd-smi lists GPU 0 as "AMD Instinct MI300X" on "gfx942" with no PCI device ID
    When I run "diescope run -- true"
    Then diescope exits 2 and writes no report
    And the error is "diescope: amd-smi couldn't read AMD Instinct MI300X's PCI device ID, so the MI300X table can't be checked"

  # ============================================================================
  # MODES AND READINGS
  # ============================================================================

  # CPX splits the GPU into 8 parts of one XCD each; the table's peaks are for 8.
  @core @recorded @error
  Scenario: run refuses an MI300X in CPX mode
    Given an MI300X whose rocprofiler-sdk device has 1 XCD
    When I run "diescope run -- true"
    Then diescope exits 2 and writes no report
    And the error is "diescope: MI300X device has 1 XCD; table: 8 (SPX)"

  # HBM is a unit of DIE-Util, so without it there's no DIE-Util to give.
  @core @recorded @error
  Scenario: run refuses an MI300X that gives no HBM reading
    Given an MI300X whose amd-smi answers neither the accumulator nor umc_activity
    When I run "diescope run -- true"
    Then diescope exits 2 and writes no report
    And the error is "diescope: amd-smi gives no HBM reading for AMD Instinct MI300X VF"

  # The units are per CU, so without a CU count there's no peak.
  @core @recorded @error
  Scenario: run refuses an MI300X whose CU count amd-smi doesn't give
    Given an MI300X at PCI bus ID "0000:c1:00.0" whose amd-smi gives no CU count
    When I run "diescope run -- true"
    Then diescope exits 2 and writes no report
    And the error is "diescope: amd-smi has no CU count for the GPU at 0000:c1:00.0"

  # Without SYS_PERFMON the shader counters read zero while the device ones tick, so a
  # busy kernel would read as idle. Run refuses before any library loads, with the line
  # setup prints.
  @core @gpu @error
  Scenario: run says when the counters need a permission it lacks
    Given an MI300X and a user without SYS_PERFMON or root
    When I run "diescope run -- sleep 2"
    Then diescope exits 2 and writes no report
    And the error is "diescope: Counters need CAP_PERFMON or root (rocprofiler-sdk's device counting reads zero without it): Run diescope as root: sudo \"$(command -v diescope)\" run -- <command>"

  # ============================================================================
  # ANOTHER READER
  # ============================================================================

  # Device counting takes one profiler at a time. Testing it needs a real second
  # reader, so it has no recorded twin.
  @core @gpu @error
  Scenario: run says when another profiler holds the MI300X's counters
    Given an MI300X with rocprofv3 counting on GPU 0
    When I run "diescope run -- sleep 2"
    Then diescope exits 2 and writes no report
    And the error has the form "diescope: <rocprofiler-sdk call>: <status text> (<status number>)"
