Feature: The Blackwell GB100 unit table
  As a person measuring a B200, B300, GB200 or GB300
  I want diescope run to recognize the chip and name its unit table
  So that the report carries unit readings for it

  # Each scenario's name in snake case is the name of the Rust test that checks it, in
  # src/collect/nvidia/units/tests.rs. The pass counts and metric status are the CUPTI
  # host-API lines in src/collect/nvidia/testdata, recorded without a GPU.

  @core @recorded
  Scenario: Compute capability picks the table
    Given the architecture NVML names is "Blackwell"
    When the compute capability is <capability>
    Then the unit table is <table>

    Examples:
      | capability | table             |
      | 10.0       | Blackwell GB100   |
      | 10.3       | Blackwell GB100   |
      | 12.0       | Blackwell         |

  @core @recorded
  Scenario: The chips GB100 covers resolve to its table
    When the CUPTI chip is GB100, GB102, GB110 or GB112
    Then the unit table is "Blackwell GB100"

  @core @recorded
  Scenario: Every table fits one pass on every chip it lists
    Given the recorded pass counts for GB100, GB102, GB110 and GB112
    Then the table's metrics need one pass on each chip
    And every metric the table reads is recorded as current on each chip
