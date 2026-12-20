Feature: Setup's NVIDIA checks
  As a person with an NVIDIA GPU
  I want setup to name what stops chip counters
  So that I fix the driver, CUPTI or permission in one pass

  # The texts are the interface: tests/gpu.rs reads "GPUs detected through NVML:".
  # Each scenario's name in snake case is the name of the Rust test that checks it, in
  # src/setup/nvidia/tests.rs.

  @core @recorded @cli
  Scenario: A machine with everything passes
    Given one GPU, libcupti 13.3 or newer, and counters open to non-admin users
    When I run "diescope setup"
    Then it prints "GPUs detected through NVML: 1", the libcupti path, and "Counters open to non-admin users"
    And diescope exits 0

  @core @recorded @error
  Scenario: Each missing piece names its fix
    Given the driver is not loaded, libcupti is too old and counters are admin-only
    When I run "diescope setup"
    Then each line says what is missing and a "fix:" line follows it
    And the counter fix offers the modprobe option, setcap and sudo
    And diescope exits 1

  @core @recorded @error
  Scenario: No libcupti at all says so
    Given no libcupti is found
    When I run "diescope setup"
    Then it prints "libcupti not found" and the curl and pip fixes

  @core @recorded @error
  Scenario: No GPU found is a failure
    Given NVML counts no GPU
    When I run "diescope setup"
    Then it prints "No GPU detected through NVML" and the driver fix

  @core @recorded @cli
  Scenario: An admin process has counter access whatever the driver says
    Given this process has CAP_SYS_ADMIN, bit 21 of CapEff
    When I run "diescope setup"
    Then it prints "Counters open: this process has CAP_SYS_ADMIN"

  @core @recorded @error
  Scenario: Profiling that cannot be verified fails
    Given /proc/driver/nvidia/params is missing or has no RmProfilingAdminOnly line
    When I run "diescope setup"
    Then it prints "Non-admin counter access could not be verified" and the modprobe fix
