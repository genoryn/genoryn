param(
    [ValidatePattern('^emulator-[0-9]+$')][string]$Device = 'emulator-5580',
    [ValidateSet('Direct', 'Play')][string]$Distribution = 'Direct',
    [string]$SdkRoot = $env:ANDROID_HOME,
    [string]$JavaRoot = $env:JAVA_HOME,
    [ValidateRange(1024,65535)][int]$DevnetRpcPort = 32334,
    [switch]$Offline,
    [switch]$QaScreenshots,
    [switch]$Visual,
    [switch]$Preview,
    [switch]$QaUnlock
)
$ErrorActionPreference = 'Stop'
if ($QaUnlock -and -not $Preview) { throw '-QaUnlock is only available with -Preview.' }
if ($Preview) {
    if ($PSBoundParameters.ContainsKey('Distribution') -and $Distribution -ne 'Play') { throw 'Store preview captures require the Play distribution.' }
    $Distribution = 'Play'
    $Visual = $true
    $QaScreenshots = $true
}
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
    if ($Visual -and -not $QaScreenshots) { throw 'Visual QA requires -QaScreenshots and a disposable wallet.' }
    # The debug app is compiled for devnet; only this local RPC is forwarded.
    # The isolated store preview uses actual mainnet state and never sends or funds coins.
    if (-not $Preview) {
        & $adb -s $Device reverse 'tcp:32334' "tcp:$DevnetRpcPort"
        if ($LASTEXITCODE -ne 0) { throw 'Could not connect the emulator to the local devnet RPC.' }
    }
    $testClass = if ($Visual) { 'VisualWalletTest' } else { 'NativeWalletTest' }
    $testBuildType = if ($Preview) { 'Preview' } else { 'Debug' }
    $arguments = @('-p', $app, '--console=plain', "connected$($Distribution)$($testBuildType)AndroidTest", "-PandroidTestBuildType=$($testBuildType.ToLowerInvariant())", "-Pandroid.testInstrumentationRunnerArguments.class=io.genoryn.wallet.$testClass")
    $qaRunId = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds().ToString()
    if ($Visual) { $arguments += "-Pandroid.testInstrumentationRunnerArguments.qaRunId=$qaRunId" }
    if ($QaUnlock) { $arguments += '-Pandroid.testInstrumentationRunnerArguments.qaUnlock=true' }
    if ($Offline) { $arguments += '--offline' }
    if ($QaScreenshots) { $arguments += '-PqaScreenshots=true' }
    & (Join-Path $app 'gradlew.bat') @arguments
    if ($LASTEXITCODE -ne 0) { throw 'Native Android instrumentation failed.' }
    if ($Visual) {
        $shots = Join-Path $repo $(if ($Preview) { 'target/design-qa/android-preview' } else { 'target/design-qa/android' })
        New-Item -ItemType Directory -Force -Path $shots | Out-Null
        & $adb -s $Device pull "/sdcard/Pictures/GenorynQA/$($testBuildType.ToLowerInvariant())/$qaRunId/." $shots
        if ($LASTEXITCODE -ne 0) { throw 'Could not retrieve Android QA screenshots.' }
        Write-Output "Visual screenshots: $shots"
    }
    Write-Output "JNI tests passed on $Device ($Distribution); reports: $app/app/build/reports/androidTests/connected"
} finally {
    $env:ANDROID_SERIAL = $previousSerial
}
