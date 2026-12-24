# Runs tests/ui/*.uitest like build-aux/ui-tests.sh, which Git Bash can't do on ARM: it is an
# emulated x64 program there and now and then ends without a word when it starts another one.
#   ui-tests.ps1 path\to\ductus.exe [script-glob]   (a build with --features test-hooks)
param([Parameter(Mandatory)][string]$Binary, [string]$Filter = "*")
$ErrorActionPreference = "Stop"
Set-Location (Resolve-Path "$PSScriptRoot\..\..")

$scripts = @(Get-ChildItem "tests\ui\$Filter.uitest")
if (-not $scripts) { throw "no UI script matches $Filter" }
$failed = @()
foreach ($script in $scripts) {
    $name = $script.BaseName
    $shots = "target/ui-shots/$name"
    Remove-Item -Recurse -Force $shots -ErrorAction SilentlyContinue
    $sandbox = "$([IO.Path]::GetTempPath())ductus-$([guid]::NewGuid())".Replace('\', '/')
    New-Item -ItemType Directory $sandbox | Out-Null

    $start = New-Object Diagnostics.ProcessStartInfo (Resolve-Path $Binary).Path
    $start.WorkingDirectory = (Get-Location).Path
    $start.UseShellExecute = $false
    $start.RedirectStandardError = $true
    $start.StandardErrorEncoding = [Text.Encoding]::UTF8
    $variables = [ordered]@{
        QT_QPA_PLATFORM = "offscreen"
        # The offscreen platform finds no fonts unless pointed at them.
        QT_QPA_FONTDIR = "$env:WINDIR\Fonts"
        DUCTUS_UI_SCRIPT = "tests/ui/$name.uitest"
        DUCTUS_UI_SHOTS = $shots
        DUCTUS_LIBRARY = "$sandbox/Notes"
        DUCTUS_CONFIG_DIR = "$sandbox/config"
        DUCTUS_DATA_DIR = "$sandbox/data"
        DUCTUS_CACHE_DIR = "$sandbox/cache"
    }
    # `# env: NAME=VALUE` lines in a script set the app's environment.
    foreach ($line in Get-Content $script.FullName -Encoding UTF8) {
        if ($line -match '^# env: (\w+)=(.*)$') { $variables[$Matches[1]] = $Matches[2] }
    }
    foreach ($key in $variables.Keys) { $start.EnvironmentVariables[$key] = $variables[$key] }

    $process = [Diagnostics.Process]::Start($start)
    $log = $process.StandardError.ReadToEndAsync()
    $ended = $process.WaitForExit(300000)
    if (-not $ended) { $process.Kill() }
    $process.WaitForExit()
    $log.Result -split '\r?\n' | Where-Object { $_ -and $_ -notmatch '^Fontconfig error' } | Write-Host
    if ($ended -and $process.ExitCode -eq 0) {
        Write-Host "PASS $name"
    } else {
        Write-Host "FAIL $name ($(if ($ended) { "exit code $($process.ExitCode)" } else { 'still running after 5 minutes' }))"
        $failed += $name
    }
    Remove-Item -Recurse -Force $sandbox
}
Write-Host "$($scripts.Count - $failed.Count) of $($scripts.Count) UI scripts passed"
if ($failed) { throw "UI tests failed: $($failed -join ', ')" }
