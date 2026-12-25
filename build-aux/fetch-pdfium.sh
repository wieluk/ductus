#!/usr/bin/env bash
# Downloads the pinned pdfium build for PLATFORM into DEST, checked against its digest.
#   fetch-pdfium.sh linux-x64|linux-arm64|win-x64|win-arm64|android-arm64|android-x64|
#                   ios-device-arm64|ios-simulator-x64 DEST
set -euo pipefail

platform=$1
dest=$2
# renovate: datasource=github-releases depName=bblanchon/pdfium-binaries
build=8230
case $platform in
  linux-x64) sha=c6574db9540041abed514ec5ab51a764a281b9c36bee764b81397ac39ead63a8 ;;
  linux-arm64) sha=2aa7b6864f8640a3d529ccbb9658c57c43a95eb311e0e6eafcf663dd44ae5842 ;;
  win-x64) sha=87e9e231c61305fb571cd18e2fa19f9d95a2f3604bd2214a82153da9bfaebdfa ;;
  win-arm64) sha=30d2aa5c8f29a75bb3cb4c722c41231b4c81eb0712125f1fc36a19d08e6d5fe9 ;;
  android-arm64) sha=ed3c3ea004f2ebba30b1f9f3866a6fdf16895cf2be135a7d276441e10d07cae8 ;;
  android-x64) sha=922abf8b534ad141235f4b8ae42281782b48d7d9d17fc6f91bd290949bc4f1a1 ;;
  ios-device-arm64) sha=bedd4089567886416f432636da4f1e87e12e9e03667e0ac3713cb0d2a8bc21e5 ;;
  ios-simulator-x64) sha=faf45bc00c10886a7840be502f9d5b515664af598ac74f752db183de82f1e843 ;;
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
