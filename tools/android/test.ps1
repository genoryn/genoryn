param(
    [ValidatePattern('^emulator-[0-9]+$')][string]$Device = 'emulator-5580',
    [string]$SdkRoot = $env:ANDROID_HOME,
    [string]$JavaRoot = $env:JAVA_HOME,
    [ValidateRange(1024,65535)][int]$DevnetRpcPort = 32334,
    [switch]$Offline,
    [switch]$QaScreenshots,
    [switch]$Visual
)
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$app = Join-Path $repo 'apps/krypton-android'
if (-not $SdkRoot) { $SdkRoot = Join-Path $env:LOCALAPPDATA 'Android/Sdk' }
if (-not $JavaRoot -or -not (Test-Path (Join-Path $JavaRoot 'bin/javac.exe'))) {
    $JavaRoot = 'C:/Program Files/Android/Android Studio/jbr'
}
if (-not (Test-Path (Join-Path $JavaRoot 'bin/javac.exe'))) { throw 'Set JavaRoot to a JDK 17 or newer.' }
$adb = Join-Path $SdkRoot 'platform-tools/adb.exe'
if (-not (Test-Path $adb)) { throw 'Set SdkRoot to the Android SDK directory.' }
$devices = & $adb devices
if (-not ($devices -match "^$([regex]::Escape($Device))\s+device\s*$")) { throw "Start the disposable QA emulator $Device first." }
$previousSerial = $env:ANDROID_SERIAL
$env:ANDROID_SERIAL = $Device
$env:JAVA_HOME = $JavaRoot
$env:ANDROID_HOME = $SdkRoot
$env:ANDROID_SDK_ROOT = $SdkRoot
try {
    if ($Visual -and -not $QaScreenshots) { throw 'Visual QA requires -QaScreenshots and disposable devnet wallets.' }
    # The debug app is compiled for devnet; only this local RPC is forwarded.
    & $adb -s $Device reverse 'tcp:32334' "tcp:$DevnetRpcPort"
    if ($LASTEXITCODE -ne 0) { throw 'Could not connect the emulator to the local devnet RPC.' }
    $testClass = if ($Visual) { 'VisualWalletTest' } else { 'NativeWalletTest' }
    $arguments = @('-p', $app, '--console=plain', 'connectedDebugAndroidTest', "-Pandroid.testInstrumentationRunnerArguments.class=io.genoryn.wallet.$testClass")
    if ($Offline) { $arguments += '--offline' }
    if ($QaScreenshots) { $arguments += '-PqaScreenshots=true' }
    & (Join-Path $app 'gradlew.bat') @arguments
    if ($LASTEXITCODE -ne 0) { throw 'Native Android instrumentation failed.' }
    if ($Visual) {
        $shots = Join-Path $repo 'target/design-qa/android'
        New-Item -ItemType Directory -Force -Path $shots | Out-Null
        & $adb -s $Device pull '/sdcard/Android/data/io.genoryn.wallet.debug/files/qa-shots/.' $shots
        if ($LASTEXITCODE -ne 0) { throw 'Could not retrieve Android QA screenshots.' }
        Write-Output "Visual screenshots: $shots"
    }
    Write-Output "JNI tests passed on $Device; reports: $app/app/build/reports/androidTests/connected/debug"
} finally {
    $env:ANDROID_SERIAL = $previousSerial
}
