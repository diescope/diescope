#!/usr/bin/env bash
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
commit=0123456789abcdef0123456789abcdef01234567
stub() {
    printf '#!/usr/bin/env bash\necho "%s"\nexit %s\n' "$1" "${2:-0}" >"$tmp/diescope"
    chmod +x "$tmp/diescope"
}
failed=0
run() {
    local name=$1 want_status=$2 want_text=$3 bin=${4:-$tmp/diescope} sha=${5:-$commit} out status
    out=$("$here/archive.sh" "$bin" x86_64 v0.5.1 "$sha" "$tmp/out" 2>&1)
    status=$?
    if [[ $status != "$want_status" || $out != *"$want_text"* ]]; then
        echo "FAIL $name: status $status, output: $out"
        failed=1
    fi
}
refused() {
    run "$@"
    if [[ -e $tmp/out ]]; then echo "FAIL $1: an archive was kept"; failed=1; fi
}
stub "diescope 0.5.0"
refused "another version" 1 "archive: --version says 'diescope 0.5.0' but the tag is v0.5.1."
stub "diescope 0.5.1 (unknown)"
refused "a suffixed version" 1 "archive: --version says 'diescope 0.5.1 (unknown)' but the tag is v0.5.1."
stub "diescope 0.5.1" 3
refused "a failing --version" 1 "archive: '$tmp/diescope --version' failed."
refused "a missing binary" 1 "archive: '$tmp/none --version' failed." "$tmp/none"
stub "diescope 0.5.1"
refused "a short commit" 1 "is not a 40-character SHA." "$tmp/diescope" 0123456
run "a good binary" 0 ""
name=diescope-0.5.1-0123456789ab-x86_64-unknown-linux-gnu.tar.gz
files=$(tar -tzf "$tmp/out/$name" 2>&1 | LC_ALL=C sort | tr '\n' ' ')
[[ $files == "LICENSE diescope " ]] || { echo "FAIL layout: $files"; failed=1; }
[[ $(ls "$tmp/out") == "$name" ]] || { echo "FAIL name: $(ls "$tmp/out")"; failed=1; }
((failed == 0)) && echo "archive-test: pass"
exit "$failed"
