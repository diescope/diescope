#!/usr/bin/env bash
set -euo pipefail
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_OBJECT_DIRECTORY GIT_COMMON_DIR GIT_PREFIX
tag=$1
repo=${2:-https://github.com/ROCm/rocprofiler-sdk}
w=$(mktemp -d)
trap 'rm -rf "$w"' EXIT
git clone --quiet --depth 1 --branch "$tag" "$repo" "$w/src"
src=$w/src
echo "repo $repo"
echo "tag $tag"
echo "commit $(git -C "$src" rev-parse HEAD)"
ver=$(grep -m1 -oE 'VERSION[[:space:]]+[0-9]+\.[0-9]+\.[0-9]+' "$src/VERSION" "$src/CMakeLists.txt" 2>/dev/null | head -1 || true)
[ -f "$src/VERSION" ] && echo "VERSION file $(cat "$src/VERSION")"
echo "cmake $ver"
inc=$src/source/include
mkdir -p "$w/gen/rocprofiler-sdk"
if [ ! -f "$inc/rocprofiler-sdk/version.h" ]; then
  IFS=. read -r M m p <<<"$(cat "$src/VERSION")"
  sed -e "s/@PROJECT_VERSION_MAJOR@/$M/;s/@PROJECT_VERSION_MINOR@/$m/;s/@PROJECT_VERSION_PATCH@/$p/" \
      -e 's/@[A-Za-z_]*@/0/g' "$inc/rocprofiler-sdk/version.h.in" > "$w/gen/rocprofiler-sdk/version.h"
fi
gcc -I"$inc" -I"$w/gen" -I/opt/rocm/include -D__HIP_PLATFORM_AMD__ "$(dirname "$0")/rocprof-abi-probe.c" -o "$w/abi"
"$w/abi"
