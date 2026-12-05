#!/usr/bin/env bash
set -euo pipefail
if [[ ${1:-} == -h || ${1:-} == --help ]]; then
    cat <<'USAGE'
usage: scripts/check.sh [BASE]

Runs the checks CI runs: cargo fmt --check, cargo clippy --all-targets
-D warnings, and cargo test, then cargo test again on the
rust-version in Cargo.toml.

With BASE (a commit or branch), only the changes since BASE are considered:
a change under src/, tests/, Cargo.*, or rust-toolchain.toml runs the Rust
checks, and a text-only change skips them. HEAD at BASE with a clean tree
runs them. Scripts named scripts/check-*.sh, if present, run as well; scripts/check-tree.sh
always scans the whole tree and is not given BASE.

The last line is "check: pass" or "check: fail".
USAGE
    exit 0
fi
fail=0
rust=1
tmp=

finish() {
    local rc=$?
    [[ -z $tmp ]] || rm -f "$tmp"
    if ((rc == 0 && fail == 0)); then
        echo "check: pass"
    else
        echo "check: fail"
        ((rc != 0)) || exit 1
    fi
}
trap finish EXIT

cd "$(git rev-parse --show-toplevel)"
base=${1:-}

is_rust_path() {
    [[ $1 == src/* || $1 == tests/* || $1 == Cargo.* || $1 == rust-toolchain.toml ]]
}

if [[ -n $base ]]; then
    git rev-parse --verify -q "$base^{commit}" >/dev/null || { echo "check: unknown base $base" >&2; exit 2; }
    tmp=$(mktemp)
    paths=()
    git diff --name-only -z --no-renames "$base...HEAD" >"$tmp"
    while IFS= read -r -d '' p; do paths+=("$p"); done <"$tmp"
    git status --porcelain -z -uall >"$tmp"
    skip=0
    while IFS= read -r -d '' e; do
        if ((skip)); then skip=0; paths+=("$e"); continue; fi
        paths+=("${e:3}")
        [[ ${e:0:2} == *[RC]* ]] && skip=1
    done <"$tmp"
    if ((${#paths[@]})); then
        rust=0
        for p in "${paths[@]}"; do
            if is_rust_path "$p"; then rust=1; break; fi
        done
    fi
fi

run() {
    echo "check: $*"
    "$@" || { echo "check: failed: $*" >&2; fail=1; }
}

if ((rust)); then
    run cargo fmt --check
    run cargo clippy --all-targets -- -D warnings
    run cargo test
    msrv=$(sed -n 's/^rust-version = "\(.*\)"/\1/p' Cargo.toml)
    run rustup toolchain install "$msrv" --profile minimal
    run env RUSTUP_TOOLCHAIN="$msrv" cargo test
fi

for s in scripts/check-*.sh; do
    [[ -e $s ]] || continue
    if [[ $s == scripts/check-tree.sh ]]; then run bash "$s"; else run bash "$s" ${base:+"$base"}; fi
done
