Feature: Library Capability
  As a person with an AMD Instinct MI300X
  I want diescope run to use the ROCm libraries my box has
  So that a newer ROCm gives a report, and a missing library names itself

  # A library is taken when every function diescope calls resolves, not by its
  # number. Only the HBM accumulator's offsets are keyed by amd-smi version, because
  # they were read on a box and moved in libamd_smi 27.

  # ============================================================================
  # ROCPROFILER-SDK
  # ============================================================================

  @core @recorded @validation
  Scenario Outline: run accepts a rocprofiler-sdk that has the functions it calls
    Given rocprofiler-sdk reports version <version> and has every function
    When I run "diescope run -- true" on an MI300X
    Then "out/report.json" has "schema" equal to 1
    And the notes include "rocprofiler_sdk <version>"

    Examples:
      | version |
      | 1.1.0   |
      | 1.4.2   |

  @core @recorded @error
  Scenario: run refuses a rocprofiler-sdk that lacks a function
    Given rocprofiler-sdk lacks "rocprofiler_query_counter_info"
    When I run "diescope run -- true" on an MI300X
    Then diescope exits 2 and writes no report
    And the error names "rocprofiler_query_counter_info"

  # ============================================================================
  # AMD-SMI
  # ============================================================================

  # 25 and 26 and 27 run; only HBM's source changes where the accumulator's layout
  # isn't recorded, and the notes say which.
  @core @recorded @validation
  Scenario Outline: run accepts libamd_smi 25, 26 and 27
    Given libamd_smi reports version <version>
    When the copy recording is written as a report folder "out"
    Then "out" holds exactly "report.json", "samples.csv", "gpu_util.csv" and "chart.csv"
    And "out/report.json" has "schema" equal to 1

    Examples:
      | version |
      | 25.1.0  |
      | 26.0.0  |
      | 26.2.2  |
      | 27.2.0  |

  # A libamd_smi too old to report its version has none of the layouts diescope reads.
  @core @recorded @error
  Scenario: run refuses a libamd_smi that can't report its version
    Given libamd_smi answers its version call as not initialized
    When I run "diescope run -- true" on an MI300X
    Then diescope exits 2 and writes no report
    And the error is "diescope: libamd_smi is older than ROCm 6.4"

  # ============================================================================
  # VERSIONS WITHOUT A RECORDED RUN
  # ============================================================================

  # The report is whole; one note says which library has no recorded twin.
  @core @recorded @validation
  Scenario: run on libraries outside the recorded runs says so in one note
    Given libamd_smi reports version 27.2.0 and rocprofiler-sdk reports version 1.4.2
    When the copy recording is written as a report folder "out"
    Then the notes in "out/report.json" include "library versions outside the recorded runs: amd_smi 27.2.0 (recorded: 26.2), rocprofiler_sdk 1.4.2 (recorded: 1.1.0)"

  # ============================================================================
  # MISSING LIBRARIES
  # ============================================================================

  @core @recorded @error
  Scenario: run without rocprofiler-sdk names the library and what the loader said
    Given an MI300X that amd-smi lists and no rocprofiler-sdk library on the path
    When I run "diescope run -- true"
    Then diescope exits 2 and writes no report
    And the error starts with "diescope: librocprofiler-sdk.so.1 not found; tried "
    And the error includes the loader's text for each path searched

  # Where /dev/kfd is missing but an AMD display device is on the PCI bus (the driver
  # isn't loaded, or a container has no /dev/kfd), the loader's error is still the one shown.
  @core @recorded @error
  Scenario Outline: run without libamd_smi on an AMD box names it and what the loader said
    Given a box with <gpu> and no libamd_smi library on the path
    When I run "diescope run -- true"
    Then diescope exits 2 and writes no report
    And the error starts with "diescope: libamd_smi not found; /dev/kfd is <kfd>; tried "
    And the error includes the loader's text for each path searched

    Examples:
      | gpu                              | kfd     |
      | /dev/kfd                         | present |
      | an AMD display device, no kfd    | missing |

  # NVIDIA and Apple boxes never see an AMD message.
  @core @recorded @error
  Scenario: run without libamd_smi and no AMD GPU says no GPU
    Given a box with no AMD device on the PCI bus and no /dev/kfd
    When I run "diescope run -- true"
    Then the error is the NVIDIA one, with no mention of libamd_smi
