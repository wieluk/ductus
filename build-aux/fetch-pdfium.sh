#!/usr/bin/env bash
# Downloads the pinned pdfium build for PLATFORM into DEST, checked against its digest.
#   fetch-pdfium.sh linux-x64|linux-arm64|win-x64|win-arm64|android-arm64|android-x64 DEST
set -euo pipefail

platform=$1
dest=$2
# renovate: datasource=github-releases depName=bblanchon/pdfium-binaries
build=8218
case $platform in
  linux-x64) sha=56a043d7a70a28d990a6dad6a72c84f7587d41c5ed763c830da58e06e3fcbc3b ;;
  linux-arm64) sha=5acb4dcb2110d5e9fbaea2c8ce2b604418e3ad3a2ca56802a880ae47856d3f4a ;;
  win-x64) sha=b2618ee0062c49b784d42457f8ec9a7fa600f2068f3a3da29abed81966eae6ec ;;
  win-arm64) sha=72514821b33ee659bbd7715ccfdd8764130045255a3220bf3081b2181d9a16de ;;
  android-arm64) sha=a6c7d074a41e049d61b6ca748fa87baed9da92db2e70f66e84cfd371db425aa3 ;;
  android-x64) sha=938d8a941e280c494900a64c81e9b3bb184a71774c02db9973d0040ac38c03b2 ;;
  *) echo "unknown platform $platform" >&2; exit 1 ;;
esac
[ -f "$dest/.$platform-$build" ] && exit 0
mkdir -p "$dest"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
curl -sSfL -o "$tmp/pdfium.tgz" \
  "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F$build/pdfium-$platform.tgz"
echo "$sha  $tmp/pdfium.tgz" | sha256sum -c - > /dev/null
tar -xzf "$tmp/pdfium.tgz" -C "$dest"
touch "$dest/.$platform-$build"
