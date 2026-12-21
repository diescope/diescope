Feature: Setup checks an AMD GPU in rocprofv3 doctor order
  As a person measuring an AMD GPU
  I want each missing piece named with its fix
  So that I can make the machine ready without guessing

  # Each scenario's name in snake case is the name of the Rust test that checks it, in
  # src/setup/amd/tests.rs.

  @core @recorded @error
  Scenario Outline: A ready machine passes and each failure names its fix
    Given a machine whose <check> fails
    When I run "diescope setup"
    Then the AMD section marks that check missing and prints <fix>

    Examples:
      | check                           | fix                                   |
      | KFD nodes                       | install the amdgpu driver             |
      | libamd_smi                      | install ROCm or set ROCM_PATH         |
