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
      | 1.2.0   |
      | 2.0.0   |

  # The recorded twin is the outline above. This one reads a real install's version.
  @core @gpu @error
  Scenario: run refuses a real ROCm with another rocprofiler-sdk
    Given an MI300X with a ROCm whose rocprofiler-sdk isn't 1.1.0
    When I run "diescope run -- true"
    Then diescope exits 2 and writes no report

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

  # 25 and 26 run; only HBM's source changes. The report's notes say which.
  @core @recorded @validation
  Scenario Outline: run accepts libamd_smi 25 and 26
    Given libamd_smi reports version <version>
    When the calib-copy recording is written as a report folder "out"
    Then "out/report.json" has a number in "results.die_util_pct", from the counter units
      alone: the recording holds no amd-smi HBM readings from its window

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
