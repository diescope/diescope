Feature: Setup prints a section for each vendor's driver
  As a person on a machine with NVIDIA or AMD GPUs
  I want setup to check my GPU's vendor
  So that the fixes it prints are the ones my machine needs

  # The drivers decide: /proc/driver/nvidia, the KFD topology folder, and an
  # AGXAccelerator service on a Mac. The AMD
  # and Apple sections print their header with a line saying their checks come in a later
  # version.
  # Each scenario's name in snake case is the name of the Rust test that checks it, in
  # src/setup/tests.rs.

  @core @recorded @cli
  Scenario: Sections follow the drivers present
    Given the drivers present are <drivers>
    When I run "diescope setup"
    Then it prints the sections <sections>, in that order

    Examples:
      | drivers        | sections            |
      | amdgpu         | AMD                 |
      | AGXAccelerator | Apple               |
      | all three      | NVIDIA, AMD, Apple  |
      | none           | NVIDIA, with a fix  |

  @core @recorded @error
  Scenario: A failed detection is an error not presence
    Given the Mac's IOReport library does not load
    When I run "diescope setup"
    Then it exits with an error that says it could not tell whether the Mac has an Apple GPU

  @core @recorded @error
  Scenario: Two sections print in turn and one failure fails the run
    Given one section whose checks pass and one with a missing piece
    When I run "diescope setup"
    Then it prints both sections and diescope exits 1
