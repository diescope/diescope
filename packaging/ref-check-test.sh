#!/usr/bin/env bash
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
printf '[package]\nname = "x"\nversion = "1.2.3"\n' >"$tmp/Cargo.toml"
mkdir "$tmp/bin"
cat >"$tmp/bin/gh" <<'STUB'
#!/usr/bin/env bash
[[ ${STUB_RUNS:-} == fail ]] && exit 1
echo "${STUB_RUNS:-0}"
STUB
chmod +x "$tmp/bin/gh"
failed=0
check() {
    local name=$1 want_status=$2 want_text=$3 ref=$4 runs=$5 manifest=$6 out status
    out=$(PATH="$tmp/bin:$PATH" STUB_RUNS=$runs GITHUB_REF=$ref GITHUB_SHA=abc123 \
        GITHUB_REPOSITORY=o/r "$here/ref-check.sh" "$manifest" 2>&1)
    status=$?
    if [[ $status != "$want_status" || $out != *"$want_text"* ]]; then
        echo "FAIL $name: status $status, output: $out"
        failed=1
    fi
}
ok=refs/tags/v1.2.3
check "a branch" 1 "'refs/heads/main' is not refs/tags/vX.Y.Z" refs/heads/main 1 "$tmp/Cargo.toml"
check "a version mismatch" 1 "tag is 1.2.4 but $tmp/Cargo.toml says '1.2.3'" refs/tags/v1.2.4 1 "$tmp/Cargo.toml"
check "no manifest" 1 "cannot read $tmp/none.toml" $ok 1 "$tmp/none.toml"
check "no ci run" 1 "no successful ci run for commit abc123" $ok 0 "$tmp/Cargo.toml"
check "an api failure" 1 "could not read ci runs for abc123" $ok fail "$tmp/Cargo.toml"
check "success" 0 "ok (v1.2.3 at abc123)" $ok 2 "$tmp/Cargo.toml"
((failed == 0)) && echo "ref-check-test: pass"
exit "$failed"
