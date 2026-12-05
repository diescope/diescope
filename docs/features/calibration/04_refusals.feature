Feature: When calibrate Won't Run
  As a person about to drive every unit of a GPU to full load
  I want calibrate to refuse a GPU where that is unsafe or the result would be wrong
  So that a calibration neither overheats a machine nor records numbers skewed by others

  # ============================================================================
  # SAFETY
  # ============================================================================

  # A passively cooled datacenter GPU relies on the chassis, and a full load can trip a
  # thermal shutdown. The fake device reports a fan, so this has no recorded twin.
  @core @gpu @error
  Scenario: calibrate refuses a datacenter GPU that reports no fan
    When I run "diescope calibrate" on a datacenter GPU that reports no fan
    Then diescope exits with an error and writes no record
    And the error is "diescope: this GPU reports no fan and is a datacenter part, so calibrate won't load it without --allow-no-fan"

  # Needs the same GPU as the scenario above, so it has no recorded twin either.
  @core @gpu @error
  Scenario: --allow-no-fan turns the refusal into a warning
    When I run "diescope calibrate --allow-no-fan" on a datacenter GPU that reports no fan
    Then stderr starts "diescope: --allow-no-fan: loading a datacenter GPU that reports no fan"
    And calibrate writes a record

  # The fake device is not in a VM, so this has no recorded twin.
  @core @gpu @error
  Scenario: calibrate refuses a GPU in a VM
    When I run "diescope calibrate" on a GPU passed through to a VM
    Then diescope exits with an error and writes no record
    And the error is "diescope: this GPU runs in a VM (PassThrough), so calibrate won't load it without --allow-vm"

  # Needs a VM, so it has no recorded twin.
  @core @gpu @error
  Scenario: --allow-vm turns the refusal into a warning
    When I run "diescope calibrate --allow-vm" on a GPU passed through to a VM
    Then stderr starts "diescope: --allow-vm: loading a GPU in a VM (PassThrough)"
    And calibrate writes a record

  # ============================================================================
  # A RESULT THAT WOULD BE WRONG
  # ============================================================================

  # Their work would skew every number. The fake device reports no other process, so
  # this has no recorded twin.
  @core @gpu @error
  Scenario: calibrate refuses a GPU another process is computing on
    When I run "diescope calibrate" on an NVIDIA GPU while a CUDA process computes on it
    Then diescope exits with an error and writes no record
    And the error starts "diescope: other processes compute on this GPU (pids "

  # calibrate has workloads only for architectures it was checked on. A Turing device
  # can't be faked, so this has no recorded twin.
  @core @gpu @error
  Scenario: calibrate refuses a Turing GPU
    When I run "diescope calibrate" on a Tesla T4
    Then diescope exits with an error and writes no record
    And the error is "diescope: calibrate has no workloads for Turing; it runs on Ampere, Ada, Hopper and Blackwell"

  # ============================================================================
  # THE COMMAND LINE
  # ============================================================================

  @core @recorded @error
  Scenario: calibrate names the GPUs there are
    When I run "diescope calibrate --device 1" on the fake device
    Then diescope exits with an error and writes no record
    And the error is "diescope: no GPU 1 here; GPUs are numbered 0 to 0"

  @core @recorded @error
  Scenario: calibrate takes no command to run
    When I run "diescope calibrate -- sleep 1" on the fake device
    Then diescope exits with an error and writes no record
    And the error is "diescope: calibrate takes no command; got sleep 1"
