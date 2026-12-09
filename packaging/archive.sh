#!/usr/bin/env bash
set -euo pipefail
usage="usage: archive.sh BINARY ARCH TAG COMMIT OUT_DIR"
bin=${1:?$usage}
arch=${2:?$usage}
tag=${3:?$usage}
commit=${4:?$usage}
out=${5:?$usage}
here=$(cd "$(dirname "$0")" && pwd)
fail() { echo "archive: $1" >&2; exit 1; }

[[ $commit =~ ^[0-9a-f]{40}$ ]] || fail "commit '$commit' is not a 40-character SHA."
line=$("$bin" --version) || fail "'$bin --version' failed."
[[ $line == "diescope ${tag#v}" ]] || fail "--version says '$line' but the tag is $tag."

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp "$bin" "$work/diescope"
cp "$here/../LICENSE" "$work/LICENSE"
mkdir -p "$out"
tar -czf "$out/diescope-${tag#v}-${commit:0:12}-$arch-unknown-linux-gnu.tar.gz" -C "$work" diescope LICENSE
