Feature: Setup fetches the Apple chip data
  As a person with an Apple silicon Mac
  I want setup to fetch the published chip data
  So that a new chip works without a new release

  # A scenario's name in snake case is its Rust test's name, in src/setup/apple/tests.rs.

  @core @recorded @error
  Scenario: A download is saved only when the reader accepts it
    Given a download that is the chip data, a 404 body, a table of schema 2, or empty
    When I run "diescope setup"
    Then only the chip data is saved; any other leaves the saved file and prints a note

  @core @recorded @error
  Scenario: A symlink anywhere in the cache path is refused
    Given a symlink at the cache folder, its chips folder, or chips/apple.json
    When I run "diescope setup"
    Then nothing is written through the symlink and a note says the fetch failed
