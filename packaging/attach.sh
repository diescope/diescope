#!/usr/bin/env bash
set -euo pipefail
usage="usage: attach.sh DIR TAG"
dir=${1:?$usage}
tag=${2:?$usage}
fail() { echo "attach: $1" >&2; exit 1; }

files=()
for arch in x86_64 aarch64; do
    found=("$dir"/diescope-"${tag#v}"-????????????-"$arch"-unknown-linux-gnu.tar.gz)
    [[ ${#found[@]} == 1 && -s ${found[0]} ]] || fail "need one $arch archive for $tag in $dir."
    files+=("${found[0]}")
done
[[ -s $dir/SHA256SUMS ]] || fail "missing $dir/SHA256SUMS."
files+=("$dir/SHA256SUMS")
for f in "${files[@]:0:2}"; do
    n=$(awk -v name="$(basename "$f")" '$2 == name || $2 == "*" name' "$dir/SHA256SUMS" | wc -l)
    [[ $n == 1 ]] || fail "SHA256SUMS has $n lines for $(basename "$f"), need 1."
done
(cd "$dir" && sha256sum -c --quiet SHA256SUMS) || fail "SHA256SUMS does not match the archives."

if state=$(gh release view "$tag" --json isDraft --jq .isDraft 2>/dev/null); then
    [[ $state == true ]] || fail "release $tag is published; not touching it."
    gh release upload "$tag" "${files[@]}"
    echo "attach: updated draft release $tag."
else
    gh release create "$tag" "${files[@]}" --draft --verify-tag --title "$tag"
    echo "attach: created draft release $tag."
fi
