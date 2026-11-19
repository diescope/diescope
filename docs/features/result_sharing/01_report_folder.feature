Feature: Report Folder
  As a person measuring a GPU
  I want a report folder to hold my run's record and samples, and only the last part of my paths
  So that I can attach it to an issue or send it on without editing it first

  # ============================================================================
  # THE FOLDER
  # ============================================================================

  @core @recorded @validation
  Scenario: A report folder holds the record, the samples and the GPU-Util spans
    When I run "diescope run --report out -- sleep 2"
    Then "out" holds exactly "report.json", "samples.csv" and "gpu_util.csv"
    And "report.json" has "schema" equal to 1

  # view's chart reads the spans, and its line has to land on the headline.
  @core @recorded @validation
  Scenario: gpu_util.csv holds the spans behind the run's GPU-Util
    When the llama recording is written as a report folder
    Then the header of "gpu_util.csv" is "t_start_s,t_end_s,gpu_util_pct,source"
    And every row's "source" is "nvml-samples"
    And GPU-Util from "gpu_util.csv", over the times "samples.csv" covers, equals
      "results.gpu_util_pct" in "report.json" within 1e-6 percentage points

  # The scenario above is its recorded twin. A real run has gaps in its chip samples
  # at each counter drain, and its spans have to follow what the GPU did.
  @core @gpu @validation
  Scenario: gpu_util.csv follows a load that starts and stops
    When I run "diescope run --report out" on a load: idle 2 s, every SM busy 4 s, idle 2 s
    Then the first and last rows of "gpu_util.csv" read under 5%
    And rows in a row read over 90% for at least 2 s
    And GPU-Util from "gpu_util.csv", over the times "samples.csv" covers, equals
      "results.gpu_util_pct" in "report.json" within 1e-6 percentage points

  # ============================================================================
  # PRIVACY
  # ============================================================================

  # A path names the person's folders, and report.json is the file people attach
  # to issues.
  @core @recorded @privacy
  Scenario Outline: run writes the command without its folders
    When I run "diescope run --report out -- true <argument>"
    Then the last element of "command" in "report.json" is "<written>"

    Examples:
      | argument                        | written      |
      | /home/ana/models/q.gguf         | …/q.gguf     |
      | --model=/home/ana/q.gguf        | …/q.gguf     |
      | '/mnt/c/Users/Ana Smith/q.gguf' | …/q.gguf     |
      | ana/q.gguf                      | …/q.gguf     |
      | /data/runs/out/                 | …/out        |
      | /home/ana                       | …/ana        |
      | q.gguf                          | q.gguf       |
      | 'sleep 2 && ./burn fma 4'       | …/burn fma 4 |
