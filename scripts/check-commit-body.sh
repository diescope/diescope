#!/usr/bin/env bash
set -euo pipefail

patterns=(
    'batch [0-9]'
    'slice [0-9]'
    'archive/'
    'private-todd-branch'
    'todd-branch'
    'build-team'
    '\.local/state'
    'diescope-results'
    'codex'
    'grok'
    'handoff'
    'review r[0-9]'
    're-review'
    'single-pass review'
    'never-public'
    '~/'
    '/home/'
)

usage() {
    cat >&2 <<'USAGE'
usage: scripts/check-commit-body.sh [BASE]

Fails when a commit message (subject or body) names team process: batch or
slice numbers, private branch names, review rounds, handoff files, result
folders or home paths. The pattern list is the array at the top of this file.

Checks every commit in BASE..HEAD. BASE defaults to origin/$MAIN_BRANCH
(main when unset), read from the environment, else from team.conf; when that
branch does not exist, only HEAD is checked. A BASE you name that does not
exist is an error (exit 1). File contents are not scanned.
It first runs itself on a throwaway repository and exits 2 if that fails.

Prints "<short sha>: <line>" per offending line and exits 1; prints
"commit-body: ok" when nothing matches. Exits 2 on usage, outside a
repository, or on a failed self-test.
USAGE
    exit 2
}

[[ $# -le 1 ]] || usage
[[ ${1:-} != -h && ${1:-} != --help ]] || usage

joined=$(IFS='|'; printf '%s' "${patterns[*]}")

hits() {
    grep -iE -e "$joined" || true
}

self_test() (
    local t out rc=0 g v
    for v in $(git rev-parse --local-env-vars); do unset "$v"; done
    t=$(mktemp -d)
    trap 'rm -rf "$t"' EXIT
    g=(git -C "$t" -c user.name=t -c user.email=t@example.com -c commit.gpgsign=false)
    "${g[@]}" init -q
    "${g[@]}" commit -q --allow-empty -m 'base' -m 'batch 1, slice 1'
    "${g[@]}" tag base
    "${g[@]}" commit -q --allow-empty -m 'Add calibrate' -m $'Measures the clock ceiling.\n\nReviewed-head: 3fbb3cf8'
    out=$(cd "$t" && CHECK_COMMIT_BODY_SELFTEST=1 bash "$self" base 2>&1) || rc=$?
    [[ $rc -eq 0 && $out == 'commit-body: ok' ]] || { echo "commit-body: self-test failed: clean range: rc=$rc $out" >&2; exit 2; }
    "${g[@]}" commit -q --allow-empty -m 'x' -m $'batch 16, slice 3\narchive/private-todd-branch'
    rc=0
    out=$(cd "$t" && CHECK_COMMIT_BODY_SELFTEST=1 bash "$self" base 2>&1) || rc=$?
    [[ $rc -eq 1 && $(grep -c '^[0-9a-f]*: ' <<<"$out") -eq 2 && $out == *'batch 16, slice 3'* && $out != *'batch 1, slice 1'* ]] ||
        { echo "commit-body: self-test failed: dirty range: rc=$rc $out" >&2; exit 2; }
    rc=0
    out=$(cd "$t" && CHECK_COMMIT_BODY_SELFTEST=1 bash "$self" nosuch 2>&1) || rc=$?
    [[ $rc -eq 1 && $out == *nosuch* ]] || { echo "commit-body: self-test failed: missing base: rc=$rc $out" >&2; exit 2; }
    rc=0
    out=$(cd "$t" && CHECK_COMMIT_BODY_SELFTEST=1 bash "$self" 2>&1) || rc=$?
    [[ $rc -eq 1 && $out == *'batch 16, slice 3'* ]] || { echo "commit-body: self-test failed: HEAD fallback: rc=$rc $out" >&2; exit 2; }
)

self=$(readlink -f "$0")
[[ -n ${CHECK_COMMIT_BODY_SELFTEST:-} ]] || self_test

root=$(git rev-parse --show-toplevel 2>/dev/null) || { echo "check-commit-body: not inside a git repository" >&2; exit 2; }
home=$(cd "$(git rev-parse --git-common-dir)/.." 2>/dev/null && pwd -P) || home=$root
conf_file=$root/team.conf
[[ -e $conf_file ]] || conf_file=$home/team.conf

main=${MAIN_BRANCH:-}
if [[ -z $main && -r $conf_file ]]; then
    # shellcheck source=/dev/null
    main=$(source "$conf_file" >/dev/null 2>&1 && printf '%s' "${MAIN_BRANCH:-}") || main=
fi
base=${1:-}
if [[ -z $base ]]; then
    base=origin/${main:-main}
    git rev-parse --verify --quiet "$base^{commit}" >/dev/null || base=
fi
if [[ -n $base ]]; then
    git rev-parse --verify --quiet "$base^{commit}" >/dev/null || { echo "check-commit-body: no such base: $base" >&2; exit 1; }
    list=$(git rev-list "$base..HEAD") || { echo "check-commit-body: cannot list commits in '$base..HEAD'" >&2; exit 2; }
else
    list=$(git rev-parse HEAD)
fi

fail=0
while IFS= read -r c; do
    [[ -n $c ]] || continue
    short=$(git log -1 --format=%h "$c")
    while IFS= read -r line; do
        echo "$short: $line"
        fail=1
    done < <(git log -1 --format=%B "$c" | hits)
done <<<"$list"

((fail == 0)) || exit 1
echo "commit-body: ok"
