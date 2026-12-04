#!/usr/bin/env bash
set -euo pipefail
cargo_toml=${1:?usage: ref-check.sh CARGO_TOML}
ref=${GITHUB_REF:?GITHUB_REF is not set}
sha=${GITHUB_SHA:?GITHUB_SHA is not set}
repo=${GITHUB_REPOSITORY:?GITHUB_REPOSITORY is not set}
fail() { echo "release-ref-check: $1" >&2; exit 1; }

[[ $ref =~ ^refs/tags/v([0-9]+\.[0-9]+\.[0-9]+)$ ]] ||
    fail "ref check failed: '$ref' is not refs/tags/vX.Y.Z. Run the workflow on a version tag."
tag_v=${BASH_REMATCH[1]}

[[ -r $cargo_toml ]] || fail "version check failed: cannot read $cargo_toml."
crate_v=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$cargo_toml" | head -n 1)
[[ $tag_v == "$crate_v" ]] ||
    fail "version check failed: tag is $tag_v but $cargo_toml says '$crate_v'."

runs=$(gh api "repos/$repo/actions/workflows/ci.yml/runs" \
    -X GET -f head_sha="$sha" -f status=success -f event=push --jq '.total_count') ||
    fail "ci check failed: could not read ci runs for $sha."
[[ $runs =~ ^[0-9]+$ && $runs -gt 0 ]] ||
    fail "ci check failed: no successful ci run for commit $sha."
echo "release-ref-check: ok (v$tag_v at $sha)"
