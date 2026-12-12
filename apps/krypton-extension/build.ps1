# Builds the Genoryn Krypton browser extension (see build.mjs for what each step does).
#   .\apps\krypton-extension\build.ps1                       release: dist\extension + dist\genoryn-extension-<version>.zip
#   .\apps\krypton-extension\build.ps1 -Mock                 test build with the stand-in engine: dist-mock\extension
#   .\apps\krypton-extension\build.ps1 -TargetDir D:\t       cargo target folder
param(
    [switch]$Mock,
    [switch]$Zip,
    [switch]$SkipCargo,
    [string]$TargetDir = ""
)
$ErrorActionPreference = "Stop"
$env:PATH = "C:\Program Files\LLVM\bin;$env:PATH"
$a = @("$PSScriptRoot\build.mjs")
if ($Mock) { $a += "--mock" }
if ($Zip) { $a += "--zip" }
if ($SkipCargo) { $a += "--skip-cargo" }
if ($TargetDir) { $a += @("--target-dir", $TargetDir) }
& node @a
exit $LASTEXITCODE
