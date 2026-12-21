Feature: Library capability
  As a person with an AMD Instinct MI300X
  I want diescope run to name the ROCm library or function that is missing

  @core @recorded @error
  Scenario: run without libamd_smi says every path it tried
    Given an MI300X with /dev/kfd and no libamd_smi
    When I run "diescope run -- true"
    Then diescope exits 2 and writes no report
    And the error starts "diescope: libamd_smi not found; tried " and gives each path's reason

  @core @recorded @error
  Scenario: run refuses a rocprofiler-sdk that lacks a function it calls
    Given a rocprofiler-sdk without rocprofiler_force_configure
    When I run "diescope run -- true" on an MI300X
    Then diescope exits 2, writes no report and names the function
