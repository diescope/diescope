Feature: Viewing Runs
  As a person with Diescope report folders on my disk
  I want diescope view to render my runs as a page I can open in a browser
  So that I can read a run, or set two side by side, without parsing files

  # ============================================================================
  # WHAT A PAGE SHOWS
  # ============================================================================

  @core @recorded @cli
  Scenario: A report folder renders as a page
    Given the report folder "llama" written from the llama recording
    When I run "diescope view llama --out page.html"
    Then the page shows GPU-Util "91.7%" and DIE-Util "52.1%"
    And the page shows a utilization gap of "39.6 percentage points"
    And the page shows the run's chart, drawn from "samples.csv" and "gpu_util.csv"

  # A failed or stopped command still writes a report, and its numbers alone would
  # read as a clean run.
  @core @recorded @cli
  Scenario Outline: The page says how a command that didn't exit 0 ended
    Given the report folder "out" whose report.json has <field> <value>
    When I run "diescope view out --out page.html"
    Then the page's status line under "out" says "<status>"

    Examples:
      | field             | value | status              |
      | exit_code         | 3     | Exit code 3         |
      | killed_by_signal  | 9     | Killed by signal 9  |
      | stopped_by_signal | 2     | Stopped by signal 2 |

  # A note can say the numbers include other work on the GPU.
  @core @recorded @cli
  Scenario: The page shows the notes run printed
    Given the report folder "out" whose report.json notes "1 other process holds a compute context on this GPU during the run"
    When I run "diescope view out --out page.html"
    Then the page shows "Note: 1 other process holds a compute context on this GPU during the run."

  @core @recorded @cli
  Scenario: Every run named is on one page
    Given the report folders "a" and "b"
    When I run "diescope view b a --out page.html"
    Then the page shows 2 runs, labeled "b" and "a", in that order

  # ============================================================================
  # THE PAGE IS ONE SAFE FILE
  # ============================================================================

  # GPU machines are usually headless, so the page has to survive scp to a laptop.
  @core @recorded @offline
  Scenario: The page is one self-contained file
    Given the report folder "out"
    When I run "diescope view out --out page.html"
    Then "page.html" loads no stylesheet, script, image or font from a file or the network

  # Report folders come from other people's machines. A page with no script
  # can't run one.
  @core @recorded @security
  Scenario: The page runs no script
    Given the report folder "out"
    When I run "diescope view out --out page.html"
    Then "page.html" contains no script element and no event handler attribute
    And the first element in its head sets the policy "default-src 'none'; style-src 'unsafe-inline'; form-action 'none'; base-uri 'none'"

  # {RLO} stands for U+202E, which turns the text after it around on screen.
  @core @recorded @security
  Scenario Outline: Text from a run is escaped
    Given a report folder where <place> holds "<text>"
    When I run "diescope view" on it with "--out page.html"
    Then the page shows the text as text, with no element added and no bidirectional control left

    Examples:
      | place                   | text                          |
      | "gpu.name"              | <img src=x onerror=alert(1)>  |
      | "gpu.name"              | </style><h1>                  |
      | "gpu.name"              | ' onfocus='x                  |
      | "gpu.name"              | NVIDIA {RLO}evil              |
      | an element of "command" | " onmouseover="x              |
      | an element of "command" | <a href=javascript:x>         |
      | an element of "notes"   | <script>alert(1)</script>     |
      | the folder name         | <img src=x onerror=x>         |

  # 0.4 wrote chart.svg into report folders, and an SVG can carry a script.
  @core @recorded @security
  Scenario: A file view doesn't read never reaches the page
    Given the report folder "out" holding "chart.svg" with a script element
    When I run "diescope view out --out page.html"
    Then "page.html" contains no script element

  # A FIFO, or a link to a device, would hang view or feed it without end, and a
  # value that isn't a finite number has no place on a chart.
  @core @recorded @security
  Scenario Outline: view refuses a report folder whose files it can't trust
    Given the report folder "out" whose <fault>
    When I run "diescope view out --out page.html"
    Then diescope exits with an error and writes no page
    And the error is "out/<file> <reason>. Pass a folder that `diescope run --report` wrote."

    Examples:
      | fault                                  | file         | reason                                   |
      | "samples.csv" is a symlink             | samples.csv  | isn't a regular file                     |
      | "gpu_util.csv" is a FIFO               | gpu_util.csv | isn't a regular file                     |
      | "samples.csv" holds "1e999"            | samples.csv  | holds a value that isn't a finite number |
      | "gpu_util.csv" has no "t_end_s" column | gpu_util.csv | lacks a t_end_s column                   |
