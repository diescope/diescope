Feature: Setup's Apple checks and chip data
  As a person with an Apple silicon Mac
  I want setup to name what stops chip counters and to fetch the chip data
  So that a new chip works without a new release

  # The order is the one xctrace_chip::open fails in. No check needs root, and setup does
  # not run the counter-profile probe. Each scenario's name in snake case is the name of
  # the Rust test that checks it, in src/setup/apple/tests.rs.

  @core @recorded @cli
  Scenario: A mac with everything passes
    Given an Apple M4 Max with a 40-core GPU on macOS 26.1, Xcode with xctrace and the Metal System Trace template, a counter profile cached for this chip, GPU cores, macOS and xctrace, and fetched chip data
    When I run "diescope setup"
    Then it prints the GPU, xctrace, template and fetch lines as "ok"
    And the profile and memory bandwidth lines as "note"
    And diescope exits 0

  @core @recorded @error
  Scenario: Each missing apple piece names its fix
    Given no Apple GPU, only the Command Line Tools, or an Xcode without the template
    When I run "diescope setup"
    Then "no Apple GPU (no AGXAccelerator in IORegistry)" has the fix "none: Diescope measures Apple silicon only"
    And the xctrace line names the xcode-select path and fixes with installing Xcode and sudo xcode-select -s
    And the template line names the missing path

  @core @recorded @cli
  Scenario: A chip without a peak is a note naming it
    Given an Apple M3 Pro with an 18-core GPU, which has no published memory bandwidth row
    When I run "diescope setup"
    Then a note says there is no published memory bandwidth for it and DIE-Util will have no External memory unit

  @core @recorded @cli
  Scenario: No cached profile is a note not a failure
    Given no counter profile is cached for this chip
    When I run "diescope setup"
    Then a note says the first capture probes each candidate for 1 s and caches the result

  @core @recorded @offline
  Scenario: A failed fetch is a note and the exit stays ok
    Given chips/apple.json cannot be fetched
    When I run "diescope setup"
    Then a note says "couldn't fetch chips/apple.json" with the cause and that run uses the embedded table
    And diescope exits 0 if every check passes

  @core @recorded @cli
  Scenario: A good download replaces the cached file
    Given a download of valid chip data
    When setup fetches it
    Then it is saved to chips/apple.json in the cache folder

  @core @recorded @error
  Scenario: A 404 keeps the old file and says why
    Given a cached chips/apple.json and a download that fails
    When setup fetches it
    Then the cached file is unchanged and the cause is named

  @core @recorded @error
  Scenario: A download that is not chip data is refused and the cache stays
    Given a cached chips/apple.json and a download that is not JSON, has a schema other than 1, no version, no rows, or a row without a numeric gbs
    When setup fetches it
    Then the cached file is unchanged and no download file is left

  @core @recorded @security
  Scenario: A link left at the download path is not written through
    Given a symlink at the download path pointing at another file
    When setup fetches chip data
    Then the other file is unchanged and chips/apple.json holds the download

  @core @recorded @cli
  Scenario: A cached profile must match chip cores macos and xctrace
    Given a profile cache whose key differs in cores, macOS or xctrace, or a malformed one
    When setup checks it
    Then it says no counter profile is cached
