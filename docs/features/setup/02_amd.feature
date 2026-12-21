Feature: Setup checks an AMD GPU in rocprofv3 doctor order
  As a person measuring an AMD GPU
  I want each missing piece named with its fix
  So that I can make the machine ready without guessing

  # Each scenario's name in snake case is the name of the Rust test that checks it, in
  # src/setup/amd/tests.rs.

  @core @recorded @error
  Scenario: A ready machine passes and each failure names its fix
    Given a machine whose <check> fails
    When I run "diescope setup"
    Then the AMD section marks that check missing and prints <fix>

    Examples:
      | check                           | fix                               |
      | KFD nodes                       | install the amdgpu driver         |
      | libamd_smi                      | install ROCm or set ROCM_PATH     |
      | rocprofiler-sdk and HSA runtime | install them, and elfutils for libdw |
      | CAP_PERFMON or root             | run diescope as root              |

  @core @recorded @error
  Scenario: Access has four outcomes
    Given /dev/kfd and the renderD devices are <state>
    When I run "diescope setup"
    Then the access check is <outcome>

    Examples:
      | state                  | outcome                     |
      | missing /dev/kfd       | missing, driver fix         |
      | no renderD device      | missing, driver fix         |
      | readable and writable  | ok                          |
      | not writable           | missing, usermod fix        |
