Feature: Version Refusals
  As a person with an AMD Instinct MI300X
  I want diescope run to refuse a ROCm library whose layouts it hasn't checked
  So that no number comes from a struct read at the wrong offsets

  # Each refusal comes before the command starts. A layout read wrong gives
  # voltages as watts or a CU count of 0, not an error.

  # ============================================================================
  # ROCPROFILER-SDK
  # ============================================================================

  @core @recorded @error
  Scenario Outline: run refuses a rocprofiler-sdk other than 1.1.0
    Given rocprofiler-sdk reports version <version>
    When I run "diescope run -- true" on an MI300X
    Then diescope exits 2 and writes no report
    And the error is "diescope: rocprofiler-sdk <version> isn't supported; checked: 1.1.0"

    Examples:
      | version |
      | 1.0.0   |
      | 1.1.1   |
      | 1.2.0   |
      | 2.0.0   |

  # The recorded twin is the outline above. This one reads a real install's version.
  @core @gpu @error
  Scenario: run refuses a real ROCm with another rocprofiler-sdk
    Given an MI300X with a ROCm whose rocprofiler-sdk is 1.2.0
    When I run "diescope run -- true"
    Then diescope exits 2 and writes no report
    And the error is "diescope: rocprofiler-sdk 1.2.0 isn't supported; checked: 1.1.0"

  # ============================================================================
  # AMD-SMI
  # ============================================================================

  @core @recorded @error
  Scenario Outline: run refuses a libamd_smi major other than 25 and 26
    Given libamd_smi reports major version <major>
    When I run "diescope run -- true" on an MI300X
    Then diescope exits 2 and writes no report
    And the error is "diescope: libamd_smi <major> isn't supported; checked: 25, 26"

    Examples:
      | major |
      | 24    |
      | 27    |
      | 28    |

  # A libamd_smi too old to report its version has none of the functions checked.
  @core @recorded @error
  Scenario: run refuses a libamd_smi that can't report its version
    Given libamd_smi answers its version call as not initialized
    When I run "diescope run -- true" on an MI300X
    Then diescope exits 2 and writes no report
    And the error is "diescope: libamd_smi is older than ROCm 6.4; checked: 25, 26"

  # 25 and 26 run; only HBM's source changes, and the notes say which.
  @core @recorded @validation
  Scenario Outline: run accepts libamd_smi 25 and 26
    Given libamd_smi reports version <version>
    When the copy recording is written as a report folder "out"
    Then "out" holds exactly "report.json", "samples.csv", "gpu_util.csv" and "chart.csv"
    And "out/report.json" has "schema" equal to 1

    Examples:
      | version |
      | 25.1.0  |
      | 26.0.0  |
      | 26.2.2  |

  # ============================================================================
  # MISSING LIBRARIES
  # ============================================================================

  @core @recorded @error
  Scenario: run without rocprofiler-sdk says which library it couldn't load
    Given an MI300X that amd-smi lists and no rocprofiler-sdk library on the path
    When I run "diescope run -- true"
    Then diescope exits 2 and writes no report
    And the error is "diescope: librocprofiler-sdk.so.1 not found"
