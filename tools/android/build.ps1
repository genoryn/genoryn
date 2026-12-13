param(
    [ValidateSet('Debug', 'Release')][string]$Configuration = 'Debug',
    [ValidateSet('Direct', 'Play')][string]$Distribution = 'Direct',
    [switch]$Bundle,
    [string]$SdkRoot = $env:ANDROID_HOME,
    [string]$JavaRoot = $env:JAVA_HOME,
    [string]$Gradle = '',
    [string[]]$Abis = @('arm64-v8a', 'x86_64'),
    [switch]$SkipNative,
    [switch]$Offline,
    [switch]$Checks,
    [switch]$QaScreenshots
)
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$app = Join-Path $repo 'apps/krypton-android'
if (-not $SdkRoot) { $SdkRoot = Join-Path $env:LOCALAPPDATA 'Android/Sdk' }
if (-not $JavaRoot -or -not (Test-Path (Join-Path $JavaRoot 'bin/javac.exe'))) {
    $JavaRoot = 'C:/Program Files/Android/Android Studio/jbr'
}
if (-not (Test-Path (Join-Path $JavaRoot 'bin/javac.exe'))) { throw 'Set JavaRoot to a JDK 17 or newer.' }
if (-not (Test-Path $SdkRoot)) { throw 'Set SdkRoot to the Android SDK directory.' }
if (-not $Gradle) {
    $wrapper = Join-Path $app 'gradlew.bat'
    if (Test-Path $wrapper) { $Gradle = $wrapper }
    else {
        $cached = Get-ChildItem -Path (Join-Path $env:USERPROFILE '.gradle/wrapper/dists/gradle-8.13-bin/*/gradle-8.13/bin/gradle.bat') -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($cached) { $Gradle = $cached.FullName } else { throw 'Gradle 8.13 is required; pass -Gradle <gradle.bat>.' }
    }
}
$env:JAVA_HOME = $JavaRoot
$env:ANDROID_HOME = $SdkRoot
$env:ANDROID_SDK_ROOT = $SdkRoot
$ndk = Join-Path $SdkRoot 'ndk/27.0.12077973/toolchains/llvm/prebuilt/windows-x86_64/bin'
if (-not (Test-Path $ndk)) { throw 'Install Android NDK 27.0.12077973 with SDK Manager.' }
$targets = @{
    'arm64-v8a' = @('aarch64-linux-android', 'aarch64-linux-android28-clang.cmd')
    'x86_64' = @('x86_64-linux-android', 'x86_64-linux-android28-clang.cmd')
}
Push-Location $repo
try {
    if (-not $SkipNative) {
        foreach ($abi in $Abis) {
            if (-not $targets.ContainsKey($abi)) { throw "Unsupported ABI: $abi" }
            $target, $compiler = $targets[$abi]
            $underscored = $target.Replace('-', '_')
            [Environment]::SetEnvironmentVariable("CARGO_TARGET_$($underscored.ToUpperInvariant())_LINKER", (Join-Path $ndk $compiler), 'Process')
            [Environment]::SetEnvironmentVariable("CC_$underscored", (Join-Path $ndk $compiler), 'Process')
            [Environment]::SetEnvironmentVariable("AR_$underscored", (Join-Path $ndk 'llvm-ar.exe'), 'Process')
            [Environment]::SetEnvironmentVariable("CARGO_TARGET_$($underscored.ToUpperInvariant())_RUSTFLAGS", '-C link-arg=-Wl,-z,max-page-size=16384 -C link-arg=-Wl,-z,common-page-size=16384', 'Process')
            & cargo build --release --locked -p krypton-android --target $target
            if ($LASTEXITCODE -ne 0) { throw "Native build failed for $abi" }
            $destination = Join-Path $app "app/src/main/jniLibs/$abi"
            New-Item -ItemType Directory -Force -Path $destination | Out-Null
            Copy-Item -LiteralPath (Join-Path $repo "target/$target/release/libkrypton_android.so") -Destination (Join-Path $destination 'libkrypton_android.so')
        }
    }
    if ($Bundle -and ($Distribution -ne 'Play' -or $Configuration -ne 'Release')) { throw 'Bundles are produced only for Play Release.' }
    $task = if ($Bundle) { 'bundlePlayRelease' } else { "assemble$Distribution$Configuration" }
    $arguments = @('-p', $app, '--console=plain', $task)
    if ($Offline) { $arguments += '--offline' }
    if ($Checks) { $arguments += @("test$($Distribution)DebugUnitTest", "lint$Distribution$Configuration") }
    if ($QaScreenshots) { $arguments += '-PqaScreenshots=true' }
    & $Gradle @arguments
    if ($LASTEXITCODE -ne 0) { throw 'Android build failed.' }
    Write-Output "Android build complete: $app/app/build/outputs/apk"
} finally { Pop-Location }

