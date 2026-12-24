#!/usr/bin/env bash
# Downloads the pinned ONNX Runtime library for PLATFORM into DEST/lib, checked against its digest.
#   fetch-onnxruntime.sh linux-x64|linux-arm64|win-x64|win-arm64|android-arm64|android-x64|ios DEST
# For iOS it is a static library for devices and the simulator, which ios/build-app.sh links.
# The handwriting recognizer loads it at runtime (crates/ductus-hwr/src/runtime.rs).
set -euo pipefail

platform=$1
dest=$2
# renovate: datasource=github-releases depName=microsoft/onnxruntime
version=1.32.0
base=https://github.com/microsoft/onnxruntime/releases/download/v$version
case $platform in
  linux-x64) file=onnxruntime-linux-x64-$version.tgz; sha=bb169b7e374731730d2ae406fb39de7be4b315f413a9132efe896261c31bb503 ;;
  linux-arm64) file=onnxruntime-linux-aarch64-$version.tgz; sha=81a46251dd90da4122f4b9ceb4433f836fbc79ee1eddffca7c09033af81a1939 ;;
  win-x64) file=onnxruntime-win-x64-$version.zip; sha=aaa1d04fcf86bd31e84b90bc0cbde80e632bd0720dcc5d8ba05c4fe45c09d127 ;;
  win-arm64) file=onnxruntime-win-arm64-$version.zip; sha=5eacf4eb3bee0cc99e280ddef563c90c561de61b1e08809fe648922326e3ce50 ;;
  android-arm64 | android-x64) file=onnxruntime-android-$version.aar; sha=8e8dbb412ed4939675a157702f0c1e3621b436a645af7f7244536ac20bfad628
    base=https://repo1.maven.org/maven2/com/microsoft/onnxruntime/onnxruntime-android/$version ;;
  # Not from Microsoft's download server for iOS, which is broken: microsoft/onnxruntime#34408.
  ios) file=microsoft.ml.onnxruntime.$version.nupkg; sha=a9150bc2992cbbb6722070da9910e1ffa989a8bfc67bdd5bb8e745ca755641db
    base=https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/$version ;;
  *) echo "unknown platform $platform" >&2; exit 1 ;;
esac
[ -f "$dest/.$platform-$version" ] && exit 0
mkdir -p "$dest/lib"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
curl -sSfL -o "$tmp/$file" "$base/$file"
echo "$sha  $tmp/$file" | sha256sum -c - > /dev/null
case $platform in
  linux-*)
    tar -xzf "$tmp/$file" -C "$tmp"
    cp "$tmp/${file%.tgz}/lib/libonnxruntime.so.$version" "$dest/lib/libonnxruntime.so"
    cp "$tmp/${file%.tgz}/LICENSE" "$dest/LICENSE" ;;
  win-*)
    # Windows' own tar reads zip files; Git Bash needn't have unzip.
    (cd "$tmp" && "$(cygpath -S)/tar.exe" -xf "$file")
    cp "$tmp/${file%.zip}/lib/onnxruntime.dll" "$dest/lib/"
    cp "$tmp/${file%.zip}/LICENSE" "$dest/LICENSE" ;;
  android-*)
    abi=$([ "$platform" = android-arm64 ] && echo arm64-v8a || echo x86_64)
    unzip -q -j "$tmp/$file" "jni/$abi/libonnxruntime.so" -d "$dest/lib"
    # The Android archive comes without its license (MIT, the same text in every release).
    curl -sSfL -o "$dest/LICENSE" "https://raw.githubusercontent.com/microsoft/onnxruntime/v$version/LICENSE"
    echo "2f07c72751aed99790b8a4869cf2311df85a860b22ded05fa22803587a48922c  $dest/LICENSE" | sha256sum -c - > /dev/null ;;
  ios)
    unzip -q -j "$tmp/$file" runtimes/ios/native/onnxruntime.xcframework.zip LICENSE -d "$tmp"
    unzip -q -o "$tmp/onnxruntime.xcframework.zip" -x '*maccatalyst*' -d "$dest/lib"
    cp "$tmp/LICENSE" "$dest/LICENSE" ;;
esac
touch "$dest/.$platform-$version"
