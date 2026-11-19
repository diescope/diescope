Feature: Finding and Opening Runs
  As a person with report folders from several machines
  I want diescope view to find the runs in the folders I name and open the page for me
  So that I can look at a fleet without listing every folder by hand

  # ============================================================================
  # FINDING RUNS
  # ============================================================================

  # Reports record no host name, so the person's folder names tell machines apart.
  @core @recorded @privacy
  Scenario: view finds runs inside a folder and labels each by its path
    Given the folder "fleet" holds the report folders "node2/run", "node1/run" and "node10/run"
    When I run "diescope view fleet"
    Then the page shows 3 runs, labeled "fleet/node1/run", "fleet/node10/run" and "fleet/node2/run", in that order

  # The page is made to be copied off the machine.
  @core @recorded @privacy
  Scenario: Labels start at the folder named
    Given a temporary folder holding the report folder "fleet/node1/run"
    When I run "diescope view" on the absolute path of "fleet"
    Then the run is labeled "fleet/node1/run"

  # A downloaded folder can link to the person's own runs, and the page is made
  # to be copied off the machine.
  @core @recorded @privacy
  Scenario: view follows no symlink
    Given the folder "theirs" holds the report folder "a"
    And a symlink "theirs/x" to the report folder "$HOME/private-run"
    When I run "diescope view theirs"
    Then the page shows 1 run, labeled "theirs/a"

  # A report folder holds only what run wrote, so nothing inside it is another run.
  @core @recorded @cli
  Scenario: view doesn't look inside a report folder
    Given the report folder "out" holds the report folder "inner"
    When I run "diescope view out"
    Then the page shows 1 run, labeled "out"

  # One broken folder in a fleet shouldn't hide the other nodes.
  @core @recorded @error
  Scenario: view skips a report folder it can't read while walking
    Given the folder "fleet" holds the report folders "node1/run" and "node2/run"
    And "fleet/node2/run/samples.csv" is a symlink
    When I run "diescope view fleet"
    Then the page shows 1 run, labeled "fleet/node1/run"
    And stderr says "diescope: skipped fleet/node2/run: fleet/node2/run/samples.csv isn't a regular file. Pass a folder that `diescope run --report` wrote."

  @core @recorded @error
  Scenario Outline: view refuses an input it can't read
    Given <input>
    When I run "diescope view <name>"
    Then diescope exits with an error and writes no page
    And the error is "<error>"

    Examples:
      | input                                          | name       | error |
      | the folder "empty" holds no report folder      | empty      | empty holds no Diescope report. Pass a folder that `diescope run --report` wrote. |
      | the folder "broken" holds only a report folder whose "samples.csv" lacks its columns | broken | broken holds no Diescope report view can read. Pass a folder that `diescope run --report` wrote. |
      | no file or folder "gone"                       | gone       | gone doesn't exist. Pass a folder that `diescope run --report` wrote. |
      | the file "notes.json"                          | notes.json | notes.json isn't a Diescope report. Pass a folder that `diescope run --report` wrote. |
      | the report folder "future" whose "schema" is 2 | future     | future is report schema 2, and this diescope reads schema 1. Run `cargo install diescope` to update. |

  # ============================================================================
  # WHERE THE PAGE GOES
  # ============================================================================

  # The inputs may be someone else's folders, kept as they came.
  @core @recorded @validation
  Scenario: view never writes into the folders it reads
    Given the report folder "out"
    When I run "diescope view out"
    Then no file in "out" is added or changed

  @core @recorded @cli
  Scenario: The page goes to the cache folder by default
    Given the report folder "out"
    And "XDG_CACHE_HOME" is a temporary folder
    When I run "diescope view out"
    Then the page is written to "$XDG_CACHE_HOME/diescope/view/index.html"
    And the terminal shows the page's path

  @core @recorded @cli
  Scenario: --out names the page
    Given the report folder "out"
    When I run "diescope view out --out fleet.html"
    Then the page is written to "fleet.html"

  # ============================================================================
  # OPENING IT
  # ============================================================================

  @core @recorded @cli
  Scenario: view opens the page when there is a display
    Given the report folder "out"
    And a session with "DISPLAY" set and no "SSH_CONNECTION"
    When I run "diescope view out"
    Then diescope runs "xdg-open" with the page's path
    And the terminal shows the page's path

  @core @recorded @cli
  Scenario: view only prints the path with no display
    Given the report folder "out"
    And a session with neither "DISPLAY" nor "WAYLAND_DISPLAY" set
    When I run "diescope view out"
    Then diescope runs no opener
    And the terminal shows the page's path

  @core @recorded @cli
  Scenario: view only prints the path over SSH
    Given the report folder "out"
    And a session with "SSH_CONNECTION" and "DISPLAY" set
    When I run "diescope view out"
    Then diescope runs no opener
    And the terminal shows the page's path

  # ============================================================================
  # GETTING THERE
  # ============================================================================

  @core @recorded @cli
  Scenario Outline: run --report prints the view command after the report's path
    When I run "diescope run --report=<folder> -- true"
    Then the line after "  Report: <folder>" on stderr is "  View: diescope view <quoted>"

    Examples:
      | folder | quoted     |
      | out    | out        |
      | my run | 'my run'   |
      | it's   | 'it'\''s'  |
      | -x     | ./-x       |
