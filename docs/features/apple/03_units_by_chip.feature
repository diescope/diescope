Feature: Units by Chip on a Mac
  As a person reading DIE-Util on a Mac
  I want each chip's units and diagnostics chosen from what its counters can show
  So that DIE-Util and its limiting unit rest on the units the chip has

  # ============================================================================
  # UNITS
  # ============================================================================

  # The unit's "recipe" waits on the owner's decision on recipes within schema 1.
  @core @recorded @validation
  Scenario: On the M1 Ultra the compute unit is FP32+FP16
    When the recorded M1 Ultra capture is written as a report folder "out"
    Then "results.units" holds "fp32_fp16" named "FP32+FP16" of class "compute"
    And "gpu.unit_table" is "xctrace:m1-ultra"

  @core @recorded @validation
  Scenario: An M1 Ultra table without F16 Utilization has FP32 alone
    When a recorded M1 Ultra capture whose counter table has F32 Utilization and no F16
      Utilization is written as a report folder "out"
    Then "results.units" holds "fp32" named "FP32" of class "compute"

  @core @recorded @validation
  Scenario: On the M4 Max the compute unit is FP32 alone
    When the recorded M4 Max capture is written as a report folder "out"
    Then the compute unit in "results.units" is "fp32" named "FP32"
    And its "recipe" is {"metric": "F32 Utilization"}
    And "gpu.unit_table" is "xctrace"

  # The unit's "recipe" waits on the owner's decision on recipes within schema 1.
  @core @recorded @validation
  Scenario: External memory on the M4 Max uses its published bandwidth
    When a recorded capture on the M4 Max with 40 GPU cores is laid out
    Then its "External memory" unit reads "GPU Bandwidth" against 546 GB/s
    And a kept bin reading 273 GiB/s with the GPU powered all of it reads 53.687%
      (273 x 1.073741824 / 546), within 0.001 percentage points

  # The unit's "recipe" waits on the owner's decision on recipes within schema 1.
  @core @recorded @validation
  Scenario: External memory on the M1 Ultra uses its published bandwidth
    When a recorded capture on the M1 Ultra with 48 GPU cores is laid out
    Then its "External memory" unit reads "GPU Read Bandwidth" plus "GPU Write Bandwidth" against 800 GB/s

  @core @recorded @validation
  Scenario: A memory-bound run on the M4 Max reads memory limited
    When the recorded M4 Max token-generation capture is written as a report folder "out"
    Then "out/report.json" has "results.limiting_unit" equal to "External memory"
    And "results.limiting_class" equal to "memory"

  # The chip data is chips.json (src/collect/apple/chips.json), read by
  # src/collect/peaks.rs: "--peaks FILE" first, else the cache `diescope setup` fills,
  # else the copy in the binary. "run" never touches the network.
  @core @recorded @validation
  Scenario: A chip in the chip data but not in the binary gets its memory unit
    Given a "--peaks" file with a row for the chip, its GPU core count and a "gbs"
    When a recorded capture on that chip is laid out
    Then its "External memory" unit is read against that row's "gbs"

  @core @recorded @validation
  Scenario: A chip with no row, or a counter table with no bandwidth counter, has no memory unit
    When a recorded capture is written for a chip or core count with no row in the chip
      data, or from a counter table with no bandwidth counter
    Then "results.units" holds the compute unit only
    And "results.memory_util_pct" is null
    And for a chip with no row "notes" has one line naming the chip, its GPU cores and
      memory, the chip data's version, "diescope setup" and "--peaks FILE"

  @core @validation
  Scenario: A "--peaks" file that is not chip data refuses the run
    When "diescope run --peaks FILE" is given a file that is missing, is not JSON, has no
      "schema" of 1, or has a row with no "gbs", "source" or "date"
    Then the run refuses before the command starts
    And the error names the path

  # Proposed: every note below, trimmed to what the unit reads.
  # main's catalog lacks "fp32_fp16" and "external_memory" until the Apple PR adds them,
  # so main writes their "meaning" as null today.
  @core @recorded @validation
  Scenario Outline: Each unit carries its meaning and note
    When a recorded capture on the <chip> is written as a report folder "out"
    Then the "<key>" unit's "meaning" is "<meaning>"
    And its "note" is "<note>"

    Examples:
      | chip     | key             | meaning | note |
      | M1 Ultra | fp32_fp16       | 32-bit and 16-bit floating-point math counted as one unit. | FP32+FP16 is F32 Utilization plus F16 Utilization. Percent of the peak at the live GPU clock, weighted by the GPU's powered-time share. |
      | M4 Max   | fp32            | The pipe that runs 32-bit floating-point math. A unit's note says what else shares it. | FP32: Instruments' F32 Utilization. Percent of the peak at the live GPU clock, weighted by the GPU's powered-time share. FP16 isn't counted on this chip. Where the chip has F16 Utilization, it is a diagnostic. |
      | M4 Max   | external_memory | The GPU's reads and writes to memory outside the GPU, potentially device memory: Apple GPUs. It can include cache traffic on work that fits the cache. | GPU Bandwidth, converted from GiB/s to GB/s, divided by 546 GB/s (Apple, https://support.apple.com/en-us/121553, read 2026-12-20; chip data 2026-12-20, embedded) and weighted by the GPU's powered-time share. |
      | M1 Ultra | external_memory | The GPU's reads and writes to memory outside the GPU, potentially device memory: Apple GPUs. It can include cache traffic on work that fits the cache. | GPU Read Bandwidth plus GPU Write Bandwidth, converted from GiB/s to GB/s, divided by 800 GB/s (Apple, https://support.apple.com/en-us/111900, read 2026-12-20; chip data 2026-12-20, embedded) and weighted by the GPU's powered-time share. |

  # ============================================================================
  # DIAGNOSTICS
  # ============================================================================

  # Proposed: the definitions of "Buffer load", "Buffer store", "Threadgroup load",
  # "Threadgroup store" and the "GPU Last Level Cache Utilization" row.
  @core @recorded @validation
  Scenario: Each listed counter the chip's table has gives one diagnostic
    Given a chip whose compute unit is FP32 alone
    When a recorded capture whose counter table has every counter below is laid out
    Then "results.diagnostics" holds, for each counter, a diagnostic with this name, key,
      recipe and definition, the first of two counters with one name winning:
      | counter | name | key | recipe | definition |
      | F16 Utilization | FP16 | fp16 | {"metric": "F16 Utilization"} | "Instruments' F16 Utilization, weighted as FP32 is. Not yet checked on known work, so not part of DIE-Util." |
      | Integer and Conditional Utilization | Integer and conditional | integer_and_conditional | {"metric": "Integer and Conditional Utilization"} | "Instruments' Integer and Conditional Utilization, weighted as FP32 is. Not yet checked on known work, so not part of DIE-Util." |
      | Integer and Complex Utilization | Integer and complex | integer_and_complex | {"metric": "Integer and Complex Utilization"} | "Instruments' Integer and Complex Utilization, weighted as FP32 is. Not yet checked on known work, so not part of DIE-Util." |
      | L1 Cache Utilization | L1 busy | l1_busy | {"metric": "L1 Cache Utilization"} | "Instruments' L1 Cache Utilization. Counter meaning unverified. Not yet checked on known work. Excluded from DIE-Util." |
      | ALU Utilization | ALU | alu | {"metric": "ALU Utilization"} | "Instruments' ALU Utilization: all ALU work together. Not part of DIE-Util." |
      | Buffer Load Utilization | Buffer load | buffer_load | {"metric": "Buffer Load Utilization"} | "Instruments' Buffer Load Utilization. Not yet checked on known work, so not part of DIE-Util." |
      | Buffer Store Utilization | Buffer store | buffer_store | {"metric": "Buffer Store Utilization"} | "Instruments' Buffer Store Utilization. Not yet checked on known work, so not part of DIE-Util." |
      | Threadgroup/Imageblock Load Utilization | Threadgroup load | threadgroup_load | {"metric": "Threadgroup/Imageblock Load Utilization"} | "Instruments' Threadgroup/Imageblock Load Utilization. Not yet checked on known work, so not part of DIE-Util." |
      | Threadgroup/Imageblock Store Utilization | Threadgroup store | threadgroup_store | {"metric": "Threadgroup/Imageblock Store Utilization"} | "Instruments' Threadgroup/Imageblock Store Utilization. Not yet checked on known work, so not part of DIE-Util." |
      | GPU Last Level Cache Utilization | Last level cache busy | last_level_cache_busy | {"metric": "GPU Last Level Cache Utilization"} | "Instruments' GPU Last Level Cache Utilization: busy time, not throughput. Not part of DIE-Util." |
      | Last Level Cache Utilization | Last level cache busy | last_level_cache_busy | {"metric": "Last Level Cache Utilization"} | "Instruments' Last Level Cache Utilization: busy time, not throughput. Not part of DIE-Util." |
      | MMU Utilization | MMU busy | mmu_busy | {"metric": "MMU Utilization"} | "Instruments' MMU Utilization: busy time, not throughput. Not part of DIE-Util." |

  @core @recorded @validation
  Scenario: Each Limiter beside the unit or a diagnostic gives one diagnostic
    Given a chip whose compute unit is FP32 alone
    When a recorded capture whose counter table has each Utilization counter and its
      Limiter is laid out
    Then "results.diagnostics" holds, for each Limiter, a diagnostic with this name, key,
      recipe and definition:
      | counter | name | key | recipe | definition |
      | F32 Limiter | FP32 limiter | fp32_limiter | {"metric": "F32 Limiter"} | "Instruments' F32 Limiter: FP32 work attempted, as a percent of the peak, weighted as FP32 is. Not part of DIE-Util." |
      | F16 Limiter | FP16 limiter | fp16_limiter | {"metric": "F16 Limiter"} | "Instruments' F16 Limiter: FP16 work attempted, as a percent of the peak, weighted as FP32 is. Not part of DIE-Util." |
      | Integer and Conditional Limiter | Integer and conditional limiter | integer_and_conditional_limiter | {"metric": "Integer and Conditional Limiter"} | "Instruments' Integer and Conditional Limiter: work attempted, as a percent of the peak, weighted as FP32 is. Not part of DIE-Util." |
      | Integer and Complex Limiter | Integer and complex limiter | integer_and_complex_limiter | {"metric": "Integer and Complex Limiter"} | "Instruments' Integer and Complex Limiter: work attempted, as a percent of the peak, weighted as FP32 is. Not part of DIE-Util." |
      | L1 Cache Limiter | L1 limiter | l1_limiter | {"metric": "L1 Cache Limiter"} | "Instruments' L1 Cache Limiter: work attempted, as a percent of the peak, weighted as FP32 is. Not part of DIE-Util." |
      | Last Level Cache Limiter | Last level cache limiter | last_level_cache_limiter | {"metric": "Last Level Cache Limiter"} | "Instruments' Last Level Cache Limiter: work attempted, as a percent of the peak, weighted as FP32 is. Not part of DIE-Util." |
      | MMU Limiter | MMU limiter | mmu_limiter | {"metric": "MMU Limiter"} | "Instruments' MMU Limiter: work attempted, as a percent of the peak, weighted as FP32 is. Not part of DIE-Util." |
    And a Limiter whose Utilization counter is not in the table gives no diagnostic

  # The summed limiter's "recipe" waits on the owner's decision on recipes within schema 1.
  # Proposed: the "FP32" definition.
  @core @recorded @validation
  Scenario: On the M1 Ultra FP32 and FP16 are parts of the unit, with one limiter
    When a recorded M1 Ultra capture whose counter table contains only F32 Utilization,
      F16 Utilization, F32 Limiter and F16 Limiter is laid out
    Then "results.diagnostics" is, in order, "FP32", "FP16", "FP32+FP16 limiter", "GPU powered"
    And "FP32" has key "fp32", recipe {"metric": "F32 Utilization"} and definition "Instruments' F32 Utilization. Percent of the peak at the live GPU clock, weighted by the GPU's powered-time share. The FP32 part of FP32+FP16, shown beside it, never a unit of its own."
    And "FP16" has key "fp16", recipe {"metric": "F16 Utilization"} and definition "Instruments' F16 Utilization, weighted as FP32 is. The FP16 part of FP32+FP16, shown beside it, never a unit of its own."
    And "FP32+FP16 limiter" has key "fp32_fp16_limiter" and definition "Instruments' F32 Limiter plus F16 Limiter: FP32 and FP16 work attempted, as a percent of the shared peak, weighted as FP32 is. Not part of DIE-Util."

  @core @recorded @validation
  Scenario: The last diagnostic is the GPU's powered share
    When a recorded capture is written as a report folder "out"
    Then the last of "results.diagnostics" is "GPU powered" with key "gpu_powered"
    And its recipe is {"metric": "IOReport GPUPH"}
    And its definition is "Share of the time the GPU was in a powered P-state (IOReport GPUPH), which each unit and counter diagnostic is weighted by. Not part of DIE-Util."

  @core @recorded @validation
  Scenario Outline: Diagnostics list the unit's parts, counters, limiters, then GPU powered
    When a recorded capture on the <chip> whose counter table has <counters> is laid out
    Then "results.diagnostics" is, in order, <diagnostics>

    Examples:
      | chip     | counters | diagnostics |
      | M1 Ultra | the recorded profile 4 table | "FP32", "FP16", "ALU", "Buffer load", "Buffer store", "Threadgroup load", "Threadgroup store", "Last level cache busy", "MMU busy", "GPU powered" |
      | M4 Max   | F32, F16, Integer and Conditional, Integer and Complex, L1 Cache and Last Level Cache Utilization | "FP16", "Integer and conditional", "Integer and complex", "L1 busy", "Last level cache busy", "GPU powered" |
      | M4 Max   | the recorded M4 Max table | "FP16", "Integer and conditional", "Integer and complex", "L1 busy", "ALU", "Last level cache busy", "MMU busy", "FP32 limiter", "FP16 limiter", "Integer and conditional limiter", "Integer and complex limiter", "L1 limiter", "Last level cache limiter", "MMU limiter", "GPU powered" |
      | M4 Max   | F32, F16, Integer and Complex, MMU and GPU Last Level Cache Utilization, and the F32, F16 and MMU Limiters | "FP16", "Integer and complex", "Last level cache busy", "MMU busy", "FP32 limiter", "FP16 limiter", "MMU limiter", "GPU powered" |
