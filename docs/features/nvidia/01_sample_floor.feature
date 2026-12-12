Feature: The NVIDIA chip sample floor
  As a person measuring an NVIDIA GPU with chip counters
  I want a counter that reads a hair below zero to keep its sample
  So that a unit that idles near zero doesn't cost me samples

  # The rule: of the first values of a chip sample, the ones that name units, a
  # reading from -1% up to 0% is clamped to 0 and its sample is kept. A reading below
  # -1% or over 200% of peak discards the whole sample. The values below are stated by
  # the rule, not measured. Each scenario's name in snake case is the name of the Rust
  # test that checks it, in src/collect/nvidia/counters.rs.

  Background:
    Given a chip sample stream with the GB205 layout and unit count

  @core @recorded @validation
  Scenario: A GB205 FP32 a hair below zero reads zero and keeps its sample
    Given a drain whose first sample reads 50 on FP32
    And later samples whose FP32 unit reads <reading>%, each with every other value at a known number
    When the samples go through the guard
    Then each later sample is <outcome>
    And a kept sample's FP32 value is 0
    And every other value in a kept sample is unchanged
    And 3 samples are counted as discarded

    Examples:
      | reading | outcome   |
      | -0.05   | kept      |
      | -1      | kept      |
      | -1.5    | discarded |
      | -1.0001 | discarded |
      | 250     | discarded |
      | 0       | kept      |

  @core @recorded @validation
  Scenario: The guard reads units only and marks past one percent
    Given samples whose first unit reads 200, 201, -0 and -1.5
    When the samples go through the guard
    Then the samples reading 200 and -0 are kept
    And the samples reading 201 and -1.5 are discarded
    And the notes include "2 chip samples were discarded because a unit read below -1% or over 200% of peak"
