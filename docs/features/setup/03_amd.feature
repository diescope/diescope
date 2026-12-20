Feature: Setup's AMD checks
  As a person with an AMD Instinct MI300X
  I want setup to name what stops chip counters, in the order a run hits it
  So that I fix each piece once

  # The order is rocprofv3 --doctor's: the driver's devices, access to them, the
  # libraries, the GPU's table, then permission. KFD gates counters on CAP_PERFMON or
  # CAP_SYS_ADMIN, so no line concerns kernel.perf_event_paranoid. Each scenario's name
  # in snake case is the name of the Rust test that checks it, in src/setup/amd/tests.rs.

  @core @recorded @cli
  Scenario: An mi300x with everything passes
    Given one GPU in the KFD topology, /dev/kfd and renderD* open, libamd_smi 26.2.2, rocprofiler-sdk 1.1.0, libhsa-runtime64 and CAP_PERFMON
    When I run "diescope setup"
    Then it prints seven "ok" lines, the GPU line being "GPU 0: AMD Instinct MI300X VF, counter table: MI300X"
    And diescope exits 0

  @core @recorded @error
  Scenario: Each missing amd piece names its fix
    Given no KFD GPU, /dev/kfd not writable, no libamd_smi, a librocprofiler-sdk that fails on libdw.so.1, no libhsa-runtime64, and no capability
    When I run "diescope setup"
    Then the topology line fixes with installing the amdgpu driver
    And "/dev/kfd is not writable by this user" fixes with usermod -a -G render,video
    And each library line keeps every name tried with its load error, and fixes with ROCm or ROCM_PATH
    And the rocprofiler-sdk fix also names elfutils
    And "Counters need CAP_PERFMON or root" fixes with running diescope as root
    And no fix runs setcap

  @core @recorded @cli
  Scenario: Cap sys admin also opens counters
    Given this process has CAP_SYS_ADMIN and not CAP_PERFMON
    When I run "diescope setup"
    Then it prints "Counters open: this process has CAP_SYS_ADMIN"

  @core @recorded @error
  Scenario: A gpu without a table has no fix to run
    Given amd-smi lists an MI250X, or an MI300X with PCI device ID 0x74a0
    When I run "diescope setup"
    Then its line says "no AMD counter table for" and the GPU, with the PCI device ID when that is the cause
    And the fix says Diescope has a counter table for the MI300X (SPX mode) only

  @core @recorded @error
  Scenario: A failure to list the gpus is the libraries line
    Given libamd_smi is version 24
    When I run "diescope setup"
    Then the line is "libamd_smi 24 isn't supported; checked: 25, 26"

  @core @recorded @error
  Scenario: A missing kfd names it
    Given /dev/kfd does not exist
    When I run "diescope setup"
    Then the access line says it does not exist and does not say the devices are open

  @core @recorded @error
  Scenario: An absent dri folder is named not passed
    Given /dev/dri cannot be listed
    When I run "diescope setup"
    Then the access line says it could not list /dev/dri and does not say the devices are open

  @core @recorded @error
  Scenario: A dri folder with no render node is named not passed
    Given /dev/dri holds no renderD* device
    When I run "diescope setup"
    Then the access line says it has no renderD* devices

  @core @recorded @error
  Scenario: A library that does not load keeps its load error
    Given a library that does not load
    When I run "diescope setup"
    Then its line names every file tried with the loader's error

  @core @recorded @cli
  Scenario: The probe reads topology and capabilities from its inputs
    Given a KFD topology folder with one GPU node and a CapEff line with bit 38
    When setup probes them
    Then it finds one GPU and CAP_PERFMON and not CAP_SYS_ADMIN
