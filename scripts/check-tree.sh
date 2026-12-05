#!/usr/bin/env bash
set -euo pipefail

usage() {
    cat >&2 <<'USAGE'
usage: scripts/check-tree.sh [FILE...]

Fails when a tracked text file carries a word from scripts/blocked-words.sh.
With no FILE it scans every file git ls-files lists, after dropping the text each
allow entry below names; with FILEs it scans only those, with no allow entries.
Prints "path:line: text" per hit and exits 1; prints "tree: ok" otherwise. A file
that cannot be scanned is a failure naming it.
USAGE
    exit 2
}

[[ ${1:-} != -h && ${1:-} != --help ]] || usage

self_test() {
    local fx out rc=0
    fx=$(dirname "$self")/../tests/fixtures/tree-scan
    out=$(CHECK_TREE_SELFTEST=1 bash "$self" "$fx/planted.md" 2>&1) || rc=$?
    [[ $rc -eq 1 && $(grep -cE ':[0-9]+: ' <<<"$out") -eq 5 ]] ||
        { echo "tree: self-test failed: planted file: rc=$rc $out" >&2; exit 2; }
    rc=0
    out=$(CHECK_TREE_SELFTEST=1 bash "$self" "$fx/clean.md" 2>&1) || rc=$?
    [[ $rc -eq 0 && $out == 'tree: ok' ]] ||
        { echo "tree: self-test failed: clean file: rc=$rc $out" >&2; exit 2; }
}

self=$(readlink -f "$0")
[[ -n ${CHECK_TREE_SELFTEST:-} ]] || self_test

here=$(dirname "$self")
# shellcheck source=scripts/blocked-words.sh
source "$here/blocked-words.sh"
joined=$(IFS='|'; printf '%s' "${blocked_words[*]}")

# path glob TAB line regex TAB reason; a hit is dropped when both match.
allow=(
    $'docs/persona.md\trental|rented|vast|runpod\tdescribes the product users and where they rent'
    $'src/calibrate/testdata/README.md\trented\trecording provenance names a cloud box'
    $'*.sh\t\\$[0-9]\tshell positional parameter, not a price'
    $'tests/run_stop.rs\t\\$[0-9]\tshell positional parameter in a test script, not a price'
    $'tests/gpu.rs\t\\$[0-9]\tshell positional parameter in a test script, not a price'
    $'Cargo.lock\tclap_builder\tcrate name clap_builder'
    $'scripts/site-fixtures.py\tlambda run\tpython lambda, not a rental'
    $'README.md\t~/\\.(cache|cargo|local/share/diescope)\tdocumented user-home install and cache folders'
    $'CHANGELOG.md\t~/\\.local/share/diescope\tdocumented user-home folder'
    $'docs/features/*\t~/(\\.cache|\\.local/share/diescope|fleet)\tdocumented user-home folders and an example folder'
    $'src/*\t~/\\.(cache|local/share/diescope)\tdocumented user-home folders in help and install text'
    $'src/calibrate/kernels/tests.rs\tcontains\\(.~/.\\)\ttest that a row cites no home path'
    $'docs/features/result_sharing/*\t/home/ana\tmade-up user in the path-redaction example'
    $'tests/run.rs\t/home/ana\tmade-up user in the path-redaction test'
    $'src/collect/nvidia/cupti/load.rs\t/home/ana\tmade-up user in the passwd-parsing test'
    $'docs/features/local_view/02_finding_runs.feature\t\\$HOME/private-run\tfixture folder name'
    $'src/view/tests.rs\tprivate(-run)?\ttest variable and fixture folder name'
    $'src/collect/apple/iokit.rs\tlibIOReport is private\tApple names that library private'
    $'src/collect/apple/probe_load.m\tStorageModePrivate\tMetal API constant'
    $'src/collect/apple/testdata/m4max_counter_info.xml\tprivate memory accesses\tApple counter description text'
    $'src/collect/apple/xctrace.rs\tthread::Builder\tstd API, not a team seat'
    $'src/collect/apple/xctrace/tests.rs\t\\$1\tshell positional parameter in a test script, not a price'
    $'src/collect/apple/xctrace_chip/tests.rs\t\\$[1-3]\tshell positional parameters in the fake xctrace scripts'
    $'src/collect/apple/calibrate.rs\t\\$[1-3]\tshell positional parameters in the recorded command'
    $'src/collect/apple/calibrate/tests.rs\t\\$[1-3]\tshell positional parameters in fake scripts'
    $'src/testdata/m4max_cal_*/report.json\t\\$[1-3]\tshell positional parameters in the recorded command'
    $'src/collect/apple/load.swift\tstorageModePrivate\ta Metal API option name'
    $'scripts/blocked-words.sh\t^ +\'[^\']*\'$\tthe word list is the pattern data itself'
    $'scripts/check-commit-body.sh\t^ +\'[^\']*\'$\tthe word list of the commit-message check is its pattern data'
    $'scripts/check-commit-body.sh\tprivate branch names|handoff files\tusage text naming what the check rejects'
    $'scripts/check-commit-body.sh\tbatch [0-9]+, slice [0-9]+|archive/private-todd-branch\tself-test commit text that must be rejected'
    $'scripts/check-tree.sh\t^ +\\$\'.*\'$\tthe allow list entries themselves, each with its reason'
    $'tests/fixtures/tree-scan/planted.md\t^A [a-z ]+: .+$\tplanted hits the self-test must find'
    $'CONTRIBUTING.md\tprivate branch names\tdescribes what the commit-body check rejects'
)


used=()
rest=

remainder() {
    local path=$1 text=$2 i entry glob re m
    for i in "${!allow[@]}"; do
        entry=${allow[i]}
        glob=${entry%%$'\t'*}
        re=${entry#*$'\t'}
        re=${re%%$'\t'*}
        # shellcheck disable=SC2053
        [[ $path == $glob ]] || continue
        shopt -s nocasematch
        while [[ $text =~ $re ]]; do
            m=${BASH_REMATCH[0]}
            [[ -n $m && $m != *$'\001'* ]] || break
            used[i]=1
            text=${text/"$m"/$'\001'}
        done
        shopt -u nocasematch
    done
    rest=$text
}

fail=0
full=0

scan() {
    local path=$1 out rc=0 hit text
    out=$(grep -nIiE -e "$joined" -- "$path" 2>&1) || rc=$?
    if ((rc > 1)); then
        echo "tree: cannot scan $path: ${out:-grep status $rc}" >&2
        fail=1
        return
    fi
    while IFS= read -r hit; do
        [[ -n $hit ]] || continue
        text=${hit#*:}
        if ((full)); then
            remainder "$path" "$text"
            shopt -s nocasematch
            [[ $rest =~ $joined ]] || { shopt -u nocasematch; continue; }
            shopt -u nocasematch
        fi
        echo "${path}:${hit%%:*}: ${text}"
        fail=1
    done <<<"$out"
}

if (($# > 0)); then
    for f in "$@"; do scan "$f"; done
else
    full=1
    cd "$(git rev-parse --show-toplevel)"
    mapfile -d '' files < <(git ls-files -z)
    ((${#files[@]})) || { echo "tree: git ls-files lists nothing" >&2; exit 2; }
    for f in "${files[@]}"; do scan "$f"; done
    for i in "${!allow[@]}"; do
        [[ -n ${used[i]:-} ]] && continue
        echo "tree: allow entry matches no hit: ${allow[i]//$'\t'/ | }" >&2
        fail=1
    done
fi

((fail == 0)) || exit 1
echo "tree: ok"
