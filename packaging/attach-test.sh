#!/usr/bin/env bash
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/bin" "$tmp/dist"
cat >"$tmp/bin/gh" <<'STUB'
#!/usr/bin/env bash
echo "gh $*" >>"$STUB_LOG"
if [[ "$1 $2" == "release view" ]]; then
    [[ ${STUB_RELEASE:-none} == none ]] && exit 1
    echo "$STUB_RELEASE"
fi
[[ "$1 $2" == "release ${STUB_FAIL:-}" ]] && exit 1
[[ "$1 $2" == "release upload" && ${STUB_ASSET:-} == exists && " $* " == *" --clobber "* ]] && exit 0
[[ "$1 $2" == "release upload" && ${STUB_ASSET:-} == exists ]] && exit 1
exit 0
STUB
chmod +x "$tmp/bin/gh"
for arch in x86_64 aarch64; do
    printf 'binary %s' "$arch" >"$tmp/dist/diescope-0.4.4-0123456789ab-$arch-unknown-linux-gnu.tar.gz"
done
(cd "$tmp/dist" && sha256sum -- *.tar.gz >SHA256SUMS)
failed=0 last=
check() {
    local name=$1 want_status=$2 want_text=$3 want_calls=$4 existing=$5 out status calls
    : >"$tmp/log"
    out=$(PATH="$tmp/bin:$PATH" STUB_LOG=$tmp/log STUB_RELEASE=$existing STUB_FAIL=${6:-} STUB_ASSET=${7:-} \
        "$here/attach.sh" "$tmp/dist" v0.4.4 2>&1)
    status=$?
    last=$out
    calls=$(cat "$tmp/log")
    if [[ $status != "$want_status" || $out != *"$want_text"* || $calls != "$want_calls" ]]; then
        echo "FAIL $name: status $status, output: $out, calls: $calls"
        failed=1
    fi
}
x86=$tmp/dist/diescope-0.4.4-0123456789ab-x86_64-unknown-linux-gnu.tar.gz
files="$x86 $tmp/dist/diescope-0.4.4-0123456789ab-aarch64-unknown-linux-gnu.tar.gz $tmp/dist/SHA256SUMS"
view="gh release view v0.4.4 --json isDraft --jq .isDraft"
create="gh release create v0.4.4 $files --draft --verify-tag --title v0.4.4"
upload="gh release upload v0.4.4 $files"
nl=$'\n'
check "no draft yet" 0 "created draft release v0.4.4" "$view$nl$create" none
check "a draft exists" 0 "updated draft release v0.4.4" "$view$nl$upload" true
check "a published release" 1 "release v0.4.4 is published; not touching it." "$view" false
check "create fails" 1 "" "$view$nl$create" none create
[[ $last != *"created draft"* ]] || { echo "FAIL create fails: success message"; failed=1; }
check "upload fails" 1 "" "$view$nl$upload" true upload
[[ $last != *"updated draft"* ]] || { echo "FAIL upload fails: success message"; failed=1; }
check "an existing asset" 1 "" "$view$nl$upload" true "" exists
[[ $last != *"updated draft"* ]] || { echo "FAIL existing asset: success message"; failed=1; }
cp "$tmp/dist/SHA256SUMS" "$tmp/sums"
for arch in x86_64 aarch64; do
    grep -v -- "-$arch-" "$tmp/sums" >"$tmp/dist/SHA256SUMS"
    check "no $arch line" 1 "SHA256SUMS has 0 lines for diescope-0.4.4-0123456789ab-$arch" "" none
done
cat "$tmp/sums" "$tmp/sums" >"$tmp/dist/SHA256SUMS"
check "a doubled line" 1 "has 2 lines for" "" none
cp "$tmp/sums" "$tmp/dist/SHA256SUMS"
printf 'tampered' >"$x86"
check "a changed archive" 1 "SHA256SUMS does not match the archives." "" none
rm "$tmp/dist/SHA256SUMS"
check "no SHA256SUMS" 1 "missing $tmp/dist/SHA256SUMS." "" none
rm "$tmp/dist/diescope-0.4.4-0123456789ab-aarch64-unknown-linux-gnu.tar.gz"
check "a missing archive" 1 "need one aarch64 archive for v0.4.4" "" none
((failed == 0)) && echo "attach-test: pass"
exit "$failed"
