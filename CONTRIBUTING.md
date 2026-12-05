# Contributing

Diescope measures how close an NVIDIA GPU's chip comes to its limit. Contributions are welcome: code, hardware runs, and unit tables for new chips.

## Where to start

Issues are the tracker. Pick an open issue, or open one first and say what you want to do. Questions and ideas go to [Discussions](https://github.com/diescope/diescope/discussions).

One issue per change, and one change per pull request.

## The loop

1. **Spec.** The issue says what to build, how to know it works, which files it touches, and what's out of scope. A maintainer labels it `verified` when the spec is accepted.
2. **Draft PR.** Build on a branch from `main`, with tests, and open a draft pull request linked to the issue. Fill in the template.
3. **Checks.** The checks below pass.
4. **Review.** Reviewers read the spec and the diff: one for Rust, one for anything that produces or explains a number, and one for any text a reader sees. Answer their findings with fixes or reasons.
5. **Merge.** A maintainer merges when the PR is labeled `ready`. Contributors don't merge or push to `main`.

## Checks

From the repository root:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

The repo pins the Rust toolchain in `rust-toolchain.toml`, so every machine runs the same Rust and clippy. To bump it, change `channel` there and fix any new lints in the same PR. The crate itself builds on Rust 1.88 and later.

`scripts/check-commit-body.sh` also fails any commit message that names team process, such as batch or slice numbers, private branch names, review rounds or home paths.

CI runs the same checks on every push and pull request, on x86_64 and ARM Linux, and runs the tests again on that oldest Rust.

Tests run on recorded data, kept beside the tests that use it, and on a fake device that stands in for a GPU, so they run on any machine. Recorded CUPTI calls are described in `src/collect/nvidia/testdata/cupti/README.md`, and CUPTI's recorded answers about the unit tables in `cupti/README.md`.

### On a GPU

A change to measurement also runs the hardware tests on a GPU:

```sh
DIESCOPE_GPU_TESTS=1 cargo test --release --test gpu
DIESCOPE_GPU_TESTS=1 cargo test --release --test run_stop
```

They need nvcc, the driver, CUPTI, and permission to read counters (`diescope setup` says what's missing). Without the module option, give the binary the capability with `sudo setcap cap_sys_admin+ep target/release/diescope` and run the test programs in `target/release/deps` directly: cargo links the binary again each time it runs, which removes the capability. Say in the PR which GPU they ran on.

## Writing

Text a reader sees, in docs, reports, CLI output, and comments:

- Plain declarative sentences that vary in length, plain verbs, sentence case.
- No em dashes, no filler, no hype.
- "Benchmark" means an industry benchmark only.
- Comments say why, not what. An `unsafe` block carries a `// SAFETY:` comment that is true.
- No secrets, tokens, or anything you can't share.

## License

Diescope is licensed under [Apache-2.0](https://github.com/diescope/diescope/blob/main/LICENSE). By opening a pull request you agree that your contribution is licensed under Apache-2.0 too.

## Labels

- **Area:** `nvidia`, `core`, `site`.
- **Type:** `bug`, `enhancement`, `documentation`, `hardware-run`, `research`.
- **State:** `verified` means the spec is accepted, or the review passed. `ready` means good to merge.
- **For newcomers:** `good first issue` and `help wanted`.

Link your pull request's issue in its description. A maintainer adds the labels.

## Releases

A maintainer cuts a release by pushing a tag `vX.Y.Z` whose number matches `version` in `Cargo.toml`, on a commit that has a passing `ci` run. The `release` workflow runs on tag pushes only. It tests the packaging scripts, builds the binary on Ubuntu 22.04 for x86_64 and aarch64, runs it on the fake device, and attaches the archives and `SHA256SUMS` to a draft release. Nothing is published: a maintainer reads the draft and publishes it.

Each archive is named `diescope-<version>-<commit>-<arch>-unknown-linux-gnu.tar.gz`, with the first 12 characters of the commit, and holds `diescope` and `LICENSE`. To pack one by hand, from a release build:

```sh
packaging/archive.sh target/release/diescope x86_64 vX.Y.Z "$(git rev-parse HEAD)" dist
bash packaging/archive-test.sh
bash packaging/attach-test.sh
bash packaging/ref-check-test.sh
```

`archive.sh` refuses a binary whose `--version` is not `diescope X.Y.Z` for the tag.

## The design

- [README.md](README.md#what-the-numbers-mean): what each number means.
- [cupti/README.md](cupti/README.md): the CUPTI bindings and the recorded answers the unit tables are tested against.
