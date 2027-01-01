#!/usr/bin/env bash
set -euo pipefail

repo=$(cd "$(dirname "$0")/.." && pwd)
version=${STREAMLAB_PACKAGE_VERSION:-$(sed -n 's/^version = "\([^"]*\)".*/\1/p' "$repo/Cargo.toml" | head -n 1)}
platform=$(uname -s | tr '[:upper:]' '[:lower:]')
machine=$(uname -m)
binary=streamlab-server
case "$platform" in
    msys*|mingw*|cygwin*) platform=windows; binary=streamlab-server.exe ;;
esac

case "$version" in
    ''|*[!a-zA-Z0-9._-]*) echo "Invalid package version: $version" >&2; exit 2 ;;
esac

if [[ -z ${STREAMLAB_PACKAGE_BIN:-} ]]; then
    make -C "$repo" build
fi
source_binary=${STREAMLAB_PACKAGE_BIN:-"$repo/target/release/$binary"}
if [[ ! -f "$source_binary" ]]; then
    echo "Release binary missing: $source_binary. Run make build first." >&2
    exit 2
fi

name=streamlab-$version-$platform-$machine
output=${1:-"$repo/dist"}
mkdir -p "$output"
staging=$(mktemp -d)
trap 'rm -rf "$staging"' EXIT
mkdir "$staging/$name"
install -m 755 "$source_binary" "$staging/$name/$binary"
install -m 644 "$repo/README.md" "$staging/$name/README.md"
tar -C "$staging" -czf "$output/$name.tar.gz" "$name"
printf '%s\n' "$output/$name.tar.gz"
