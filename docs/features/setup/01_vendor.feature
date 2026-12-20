Feature: Setup prints a section for each vendor's driver
  As a person on any machine Diescope supports
  I want setup to describe my GPU's vendor, not NVIDIA's
  So that the fixes it prints are the ones my machine needs

  # The drivers decide: /proc/driver/nvidia, the amdgpu driver's KFD topology nodes,
  # and an AGXAccelerator service on a Mac. Each scenario's name in snake case is the
  # name of the Rust test that checks it, in src/setup/tests.rs.

  @core @recorded @cli
  Scenario: Sections follow the drivers present
    Given the drivers present are <drivers>
    When I run "diescope setup"
    Then it prints the sections <sections>, in that order

    Examples:
      | drivers        | sections    |
      | NVIDIA         | NVIDIA      |
      | amdgpu         | AMD         |
      | Apple GPU      | Apple       |
      | NVIDIA, amdgpu | NVIDIA, AMD |

  @core @recorded @error
  Scenario: A machine with no driver is one failing section
    Given no NVIDIA, amdgpu or Apple GPU driver is present
    When I run "diescope setup"
    Then it prints "No GPU" and "No NVIDIA, AMD or Apple GPU driver found" with a fix
    And diescope exits 1

  @core @recorded @cli
  Scenario: Two sections render in order
    Given the NVIDIA and amdgpu drivers are both present
    When I run "diescope setup"
    Then the NVIDIA section prints, a blank line, then the AMD section
    And a last line says run opens NVIDIA GPUs first and AMD GPUs are measured on a box with no NVIDIA driver

  @core @recorded @cli
  Scenario: A note prints as a note and passes
    Given a section with a line that is a note
    When I run "diescope setup"
    Then the line starts with "note" instead of "ok"
    And it does not change the exit code
