#!/usr/bin/env bash
# Builds target/ios/<device|simulator>/Ductus.app, unsigned, and for devices the .ipa in dist/.
#   build-app.sh device|simulator
# Needs a Mac with Xcode, Rust (aarch64-apple-ios or x86_64-apple-ios) and Qt 6.10 for iOS plus the
# same Qt for macOS: QT_IOS, QT_HOST. TEST_HOOKS=1 adds the UI test driver.
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
: "${QT_IOS:?}" "${QT_HOST:?}"
case ${1:?device or simulator} in
  device) target=aarch64-apple-ios arch=arm64 sdk=iphoneos platform=iPhoneOS
    pdfium=ios-device-arm64 slice=ios-arm64 triple=arm64-apple-ios ;;
  # Qt for iOS has no simulator libraries for Apple's own processors.
  simulator) target=x86_64-apple-ios arch=x86_64 sdk=iphonesimulator platform=iPhoneSimulator
    pdfium=ios-simulator-x64 slice=ios-arm64_x86_64-simulator triple=x86_64-apple-ios-simulator ;;
  *) echo "device or simulator, not $1" >&2; exit 1 ;;
esac
version=${VERSION:-$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)}
build=$root/target/ios/$1
hooks=
[ "${TEST_HOOKS:-0}" = 0 ] || hooks="--features test-hooks"

# The oldest iOS that Qt 6.10 runs on.
export IPHONEOS_DEPLOYMENT_TARGET=17.0

build-aux/fetch-pdfium.sh "$pdfium" "$build/pdfium"
build-aux/fetch-onnxruntime.sh ios "$root/target/ios/onnxruntime"

# Microsoft only has a static library, but Ductus loads ONNX Runtime at runtime.
static=$root/target/ios/onnxruntime/lib/onnxruntime.xcframework/$slice/onnxruntime.framework
runtime=$build/onnxruntime.framework
mkdir -p "$runtime"
cp "$static/Info.plist" "$runtime/"
plutil -replace MinimumOSVersion -string "$IPHONEOS_DEPLOYMENT_TARGET" "$runtime/Info.plist"
plutil -replace CFBundleSupportedPlatforms -json "[\"$platform\"]" "$runtime/Info.plist"
xcrun --sdk "$sdk" clang++ -dynamiclib -target "${triple/ios/ios$IPHONEOS_DEPLOYMENT_TARGET}" \
  -Wl,-force_load,"$static/onnxruntime" -framework Foundation -weak_framework CoreML \
  -framework Network -framework UIKit -lsqlite3 -lz \
  -Wl,-dead_strip -Wl,-exported_symbol,_OrtGetApiBase \
  -install_name @rpath/onnxruntime.framework/onnxruntime -o "$runtime/onnxruntime"

export QMAKE=$QT_IOS/bin/qmake
# The desktop rcc compresses with zstd, which Qt for iOS lacks.
export CXX_QT_AUTORCC_OPTIONS=--no-zstd
# Qt 6.10 uses __yield() without its header, which Xcode 26 refuses.
[ "$arch" != arm64 ] || export TARGET_CXXFLAGS="-include arm_acle.h"
# shellcheck disable=SC2086 # hooks is two words or none.
cargo rustc --release --locked -p ductus-qt --lib --crate-type staticlib --target "$target" $hooks

CXXFLAGS=${TARGET_CXXFLAGS:-} "$QT_IOS/bin/qt-cmake" -S build-aux/ios -B "$build/cmake" -G Xcode \
  -DQT_HOST_PATH="$QT_HOST" -DCMAKE_OSX_SYSROOT="$sdk" -DCMAKE_OSX_ARCHITECTURES="$arch" \
  -DCMAKE_OSX_DEPLOYMENT_TARGET="$IPHONEOS_DEPLOYMENT_TARGET" \
  -DDUCTUS_LIBRARY="$root/target/$target/release/libductus_qt.a" \
  -DDUCTUS_FRAMEWORKS="$build/pdfium/lib/pdfium.framework;$runtime" \
  -DDUCTUS_VERSION="$version" -DDUCTUS_TEST_HOOKS="${hooks:+1}"
cmake --build "$build/cmake" --config Release -- -sdk "$sdk" -quiet
rm -rf "$build/Ductus.app"
cp -R "$build/cmake/Release-$sdk/Ductus.app" "$build/"

# The licenses of what the app bundles.
mkdir -p "$build/Ductus.app/licenses"
cp LICENSE "$build/Ductus.app/licenses/ductus.txt"
cp "$build/pdfium/LICENSE" "$build/Ductus.app/licenses/pdfium.txt"
cp "$root/target/ios/onnxruntime/LICENSE" "$build/Ductus.app/licenses/onnxruntime.txt"
cp "$root/crates/ductus-search/words/LICENSE" "$build/Ductus.app/licenses/words.txt"

# Whoever installs it signs it with their own Apple ID.
if [ "$1" = device ]; then
  ipa=$root/dist/Ductus-$version-ios-arm64.ipa
  rm -rf "$build/Payload" "$ipa"
  mkdir -p "$build/Payload" "$root/dist"
  cp -R "$build/Ductus.app" "$build/Payload/"
  (cd "$build" && zip -qry "$ipa" Payload)
fi
