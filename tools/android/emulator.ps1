param([string]$SdkRoot = "$env:LOCALAPPDATA/Android/Sdk")
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$folder = Join-Path $repo '.local/android-qa'
New-Item -ItemType Directory -Force -Path $folder | Out-Null
$adb = Join-Path $SdkRoot 'platform-tools/adb.exe'
$emulator = Join-Path $SdkRoot 'emulator/emulator.exe'
$devices = & $adb devices
if ($devices -match 'emulator-5580\s+device') { Write-Output 'QA emulator already ready'; exit 0 }
# Read-only disk overlay: the existing Android Studio device and its data stay unchanged.
$p = Start-Process -FilePath $emulator -WindowStyle Hidden -PassThru -ArgumentList @('-avd','Medium_Phone_API_36.0','-port','5580','-read-only','-no-window','-no-snapshot-load','-no-snapshot-save','-no-audio','-gpu','swiftshader_indirect','-memory','4096') -RedirectStandardOutput (Join-Path $folder 'emulator.log') -RedirectStandardError (Join-Path $folder 'emulator-error.log')
$p.Id | Set-Content -LiteralPath (Join-Path $folder 'emulator.pid')
for ($i=0; $i -lt 90; $i++) {
    Start-Sleep -Seconds 2
    $boot = & $adb -s emulator-5580 shell getprop sys.boot_completed 2>$null
    if ($boot -match '1') { Write-Output 'QA emulator booted on emulator-5580'; exit 0 }
    if ($p.HasExited) { throw 'QA emulator exited; inspect its local logs.' }
}
throw 'QA emulator did not finish booting within three minutes.'

