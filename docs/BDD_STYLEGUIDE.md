# Feature file style guide

Feature files are Diescope's specs. They say what a change does in terms a user can
check. Nothing executes them; each scenario names one Rust test, and the test
carries the scenario's name in snake case, so `grep` finds one from the other.

The files under [features/](features/) are the reference set. Read them before
writing new ones; this guide only states the rules they follow.

## Layout

```
docs/features/{feature_name}/
  README.md              overview, scope, rollout, open questions
  01_{aspect}.feature    numbered in the order a reader meets them
  02_{aspect}.feature
```

- Names are `snake_case` with a two-digit prefix.
- A file holds 5 to 15 scenarios and stays under 200 lines. Split by aspect when it
  grows past either.
- Every feature directory has a README.

## Features and scenarios

- The feature opens with a user story: `As a`, `I want`, `So that`.
- `Background` holds only the steps every scenario in the file needs, three at most.
- `Given` declares state ("a report folder from a run without chip counters"),
  never the actions that built it.
- `When` is one action, usually one `diescope` command.
- `Then` names exact values: field names, numbers, file names, and error text in
  quotes. "It works" isn't an outcome.
- Every scenario stands alone. None depends on another having run.
- `Scenario Outline` is for 3 to 10 variations of one behavior. Fewer than that,
  write separate scenarios.
- Text a scenario proposes and nobody has accepted yet, such as new error wording,
  is marked `# Proposed` and listed in the README's open questions.

## Tags

Two or three tags per scenario, in this order, one from each row that applies:

| Order | Category | Tags |
| --- | --- | --- |
| 1 | Priority | `@core` must hold to ship, `@advanced` can follow |
| 2 | Environment | `@recorded` tested on recorded data, `@gpu` needs a real GPU |
| 3 | Aspect | `@validation`, `@error`, `@privacy`, `@security`, `@compat`, `@offline`, `@cli` |

Tag scenarios, not features. Most test runs have no GPU, so a `@gpu` scenario also
needs a `@recorded` twin, or the README says why it can't have one. In a `@recorded`
scenario, `diescope run` runs on the fake device (`DIESCOPE_TEST=fake-device`), and
a report folder comes from it, or from a recording in `src/testdata/` when the
scenario names one.

## Language

The writing rules in [CONTRIBUTING.md](../CONTRIBUTING.md#writing) apply. In
addition:

- Present tense, active voice: "view writes", not "is written by view".
- Name what the user sees: commands, flags, files, fields. Never internal types or
  function names.
- Section comments group scenarios. Other comments say why a scenario exists, never
  what it does.
- Two-space indentation. Lines stay under 100 characters, except a quoted message
  or a table row holding one, which stays whole on one line so `grep` finds it.

## Before a feature file is done

1. The README's rollout names every file with one line on what it covers.
2. Every `# Proposed` is in the README's open questions.
3. Every scenario has 2 or 3 tags in order.
4. No scenario names an implementation detail a refactor could change.
