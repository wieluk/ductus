# Builds dist/Ductus-<version>-windows-<x64|arm64>.zip and -setup.exe, for the processor Rust builds for.
# Needs Rust (MSVC), Qt 6.10 for MSVC (QT_ROOT_DIR), Git Bash and Inno Setup 6.
#   package.ps1 [-Version 0.2.0] [-SkipTests] [-NoInstaller] [-NoPackage (build and test only)]
param(
    [string]$Version = "",
    [switch]$SkipTests,
    [switch]$NoInstaller,
    [switch]$NoPackage
)
$ErrorActionPreference = "Stop"
Set-Location (Resolve-Path "$PSScriptRoot\..\..")

if (-not $env:QT_ROOT_DIR) { throw "QT_ROOT_DIR must point at Qt for MSVC" }
if (-not $Version) {
    $Version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"$' | Select-Object -First 1).Matches[0].Groups[1].Value
}
$arch = if ((rustc -vV) -match '^host: aarch64') { "arm64" } else { "x64" }
# Git Bash by path: a bare `bash` can be WSL's.
$bash = Join-Path $env:ProgramFiles "Git\bin\bash.exe"
$env:QMAKE = "$env:QT_ROOT_DIR\bin\qmake.exe"
# The UI tests need the test hooks, which packages never carry: only ductus-qt builds twice.
if (-not $SkipTests) {
    cargo build --release --locked -p ductus-qt --features test-hooks
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
    Copy-Item target\release\ductus.exe target\release\ductus-test.exe
}
if (-not $NoPackage) {
    cargo build --release --locked -p ductus-qt
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
}

$app = "target\windows\Ductus"
Remove-Item -Recurse -Force $app -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $app | Out-Null
Copy-Item target\release\ductus.exe $app\
& $bash build-aux/fetch-pdfium.sh win-$arch target/pdfium
if ($LASTEXITCODE -ne 0) { throw "pdfium download failed" }
Copy-Item target\pdfium\bin\pdfium.dll $app\
& $bash build-aux/fetch-onnxruntime.sh win-$arch target/onnxruntime
if ($LASTEXITCODE -ne 0) { throw "ONNX Runtime download failed" }
Copy-Item target\onnxruntime\lib\onnxruntime.dll $app\
Copy-Item LICENSE $app\LICENSE.txt
New-Item -ItemType Directory -Force $app\licenses | Out-Null
Copy-Item target\pdfium\LICENSE $app\licenses\pdfium.txt
Copy-Item target\onnxruntime\LICENSE $app\licenses\onnxruntime.txt
Copy-Item crates\ductus-search\words\LICENSE $app\licenses\words.txt
# The MSVC runtime goes next to ductus.exe, so neither the zip nor the installer needs the
# VC++ redistributable on the machine (windeployqt would only add its installer).
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$tools = "Microsoft.VisualStudio.Component.VC.Tools.$(if ($arch -eq 'arm64') { 'ARM64' } else { 'x86.x64' })"
$vs = & $vswhere -latest -products * -requires $tools -property installationPath
$crt = Get-ChildItem "$vs\VC\Redist\MSVC\*\$arch\Microsoft.VC*.CRT" -Directory -ErrorAction SilentlyContinue |
    Where-Object { $_.Parent.Parent.Name -match '^\d+(\.\d+)+$' } |
    Sort-Object { [version]$_.Parent.Parent.Name } | Select-Object -Last 1
if (-not $crt) { throw "MSVC runtime not found under $vs" }
Copy-Item "$($crt.FullName)\*.dll" $app\
# Qt Quick renders with Direct3D 11 and ships its shaders compiled, so DXC isn't needed.
& "$env:QT_ROOT_DIR\bin\windeployqt.exe" --release --no-translations --no-compiler-runtime `
    --no-system-dxc-compiler --qmldir crates\ductus-qt\qml $app\ductus.exe
if ($LASTEXITCODE -ne 0) { throw "windeployqt failed" }
# Qt Multimedia finds the microphone and the speaker with its Windows plugin; FFmpeg would only add codecs.
Remove-Item -Force $app\multimedia\ffmpegmediaplugin.dll, $app\avcodec-*.dll, $app\avformat-*.dll, $app\avutil-*.dll, $app\swresample-*.dll, $app\swscale-*.dll -ErrorAction SilentlyContinue
# windeployqt only adds the Windows platform; the UI tests need offscreen.
Copy-Item "$env:QT_ROOT_DIR\plugins\platforms\qoffscreen.dll" $app\platforms\

if (-not $SkipTests) {
    # Next to the deployed Qt, pdfium and ONNX Runtime it needs, with the QtTest packages lack.
    Copy-Item target\release\ductus-test.exe $app\
    $qtTest = -not (Test-Path $app\Qt6Test.dll)
    if ($qtTest) { Copy-Item "$env:QT_ROOT_DIR\bin\Qt6Test.dll" $app\ }
    & "$PSScriptRoot\ui-tests.ps1" $app\ductus-test.exe
    Remove-Item $app\ductus-test.exe
    if ($qtTest) { Remove-Item $app\Qt6Test.dll }
}

if ($NoPackage) { exit 0 }
New-Item -ItemType Directory -Force dist | Out-Null
$zip = "dist\Ductus-$Version-windows-$arch.zip"
Remove-Item -Force $zip -ErrorAction SilentlyContinue
Compress-Archive -Path $app -DestinationPath $zip
if ($NoInstaller) { exit 0 }

$iscc = (Get-Command iscc.exe -ErrorAction SilentlyContinue).Source
if (-not $iscc) { $iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" }
& $iscc /Qp "/DAppVersion=$Version" "/DArch=$arch" "/DSourceDir=$((Resolve-Path $app).Path)" "/DOutputDir=$((Resolve-Path dist).Path)" build-aux\windows\ductus.iss
if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed" }
