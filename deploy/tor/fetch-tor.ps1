<#
Downloads the official Tor Expert Bundle for Windows x86_64, checks it, and puts what the
wallet needs into a folder that the Windows installer packs as `tor\` next to
krypton-wallet.exe:

  powershell -NoProfile -ExecutionPolicy Bypass -File deploy\tor\fetch-tor.ps1 -Out <payload>\tor

The folder gets tor.exe, the GeoIP files, Tor's license and those of the libraries built into
tor.exe (licenses\), and VERSION.txt. The bundle's pluggable transports (bridges) are left out.

Checks, in this order; any failure stops with exit code 1 and leaves -Out untouched:
  1. the SHA-256 pinned below;
  2. the same hash in the published sha256sums-signed-build.txt of that version;
  3. the OpenPGP signature of the Tor Browser Developers (primary key below) on the bundle,
     when gpg is found (on PATH, or the one of Git for Windows). -RequireSignature makes a
     missing gpg an error.

A newer Tor: take the version from https://www.torproject.org/download/tor/ (the stable one,
not an alpha), check the signature of tor-expert-bundle-windows-x86_64-<version>.tar.gz, then
set $Version and $Sha256 below.

Tor is free software under the 3-clause BSD license (licenses\tor.txt).
#>
param(
  [Parameter(Mandatory = $true)][string]$Out,
  [string]$Cache = (Join-Path $env:TEMP 'genoryn-tor-cache'),
  [switch]$RequireSignature
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$Version = '16.0.4'
$Sha256 = 'a604c095282582fb7a466a47c945715f0ea148cbe8bbfe71a070970c702dbbd9'
$Signer = 'EF6E286DDA85EA2A4BA7DE684E2C6E8793298290'
$File = "tor-expert-bundle-windows-x86_64-$Version.tar.gz"
$Base = "https://dist.torproject.org/torbrowser/$Version"

function Fail($m) { Write-Host "fetch-tor: FAILED: $m"; exit 1 }
function Say($m) { Write-Host "fetch-tor: $m" }
function Hash($p) { (Get-FileHash -Algorithm SHA256 $p).Hash.ToLowerInvariant() }
function Get($url, $to) {
  try { Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $to -TimeoutSec 600 }
  catch { Fail "download of $url failed: $($_.Exception.Message)" }
}

New-Item -ItemType Directory -Force $Cache | Out-Null
$tgz = Join-Path $Cache $File
if (-not (Test-Path $tgz) -or (Hash $tgz) -ne $Sha256) {
  Say "downloading $Base/$File"
  Get "$Base/$File" $tgz
}
$got = Hash $tgz
if ($got -ne $Sha256) { Remove-Item $tgz -Force; Fail "SHA-256 of $File is $got, pinned $Sha256" }
Say "SHA-256 matches the pinned $Sha256"

$sums = Join-Path $Cache "sha256sums-signed-build-$Version.txt"
Get "$Base/sha256sums-signed-build.txt" $sums
$line = Select-String -Path $sums -SimpleMatch $File | Select-Object -First 1
if (-not $line -or ($line.Line -split '\s+')[0].ToLowerInvariant() -ne $Sha256) {
  Fail "sha256sums-signed-build.txt of $Version does not list $File with the pinned hash"
}
Say 'the published sha256sums-signed-build.txt lists the same hash'

$gpg = (Get-Command gpg -ErrorAction SilentlyContinue | Select-Object -First 1).Source
if (-not $gpg -and (Test-Path 'C:\Program Files\Git\usr\bin\gpg.exe')) { $gpg = 'C:\Program Files\Git\usr\bin\gpg.exe' }
if ($gpg) {
  $asc = "$tgz.asc"
  Get "$Base/$File.asc" $asc
  $key = Join-Path $Cache 'torbrowser-signing-key.asc'
  Get "https://keys.openpgp.org/vks/v1/by-fingerprint/$Signer" $key
  # A keyring of its own, by a relative path (the gpg of Git for Windows misreads C:\ paths).
  Push-Location $Cache
  try {
    Remove-Item gnupg -Recurse -Force -ErrorAction SilentlyContinue
    New-Item -ItemType Directory gnupg | Out-Null
    $ErrorActionPreference = 'Continue'
    # No agent: one left running keeps the caller's output pipe open, and a release waits on it.
    & $gpg --homedir gnupg --batch --no-autostart --quiet --import (Split-Path -Leaf $key) 2>&1 | Out-Null
    $status = & $gpg --homedir gnupg --batch --no-autostart --status-fd 1 --verify (Split-Path -Leaf $asc) $File 2>$null
    $ErrorActionPreference = 'Stop'
  } finally {
    $gpgconf = Join-Path (Split-Path $gpg) 'gpgconf.exe'
    if (Test-Path $gpgconf) { & $gpgconf --homedir gnupg --kill gpg-agent 2>&1 | Out-Null }
    Pop-Location
  }
  $valid = $status | Where-Object { $_ -match '^\[GNUPG:\] VALIDSIG ' -and $_.Trim().EndsWith(" $Signer") }
  if (-not $valid) { Fail "no valid signature of the Tor Browser Developers ($Signer) on $File" }
  Say "signature of the Tor Browser Developers ($Signer) is valid"
} elseif ($RequireSignature) {
  Fail 'gpg not found, and -RequireSignature was given'
} else {
  Say 'gpg not found: signature not checked (the pinned hash and the published sums were)'
}

$work = Join-Path $Cache "unpack-$PID"
Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $work | Out-Null
& "$env:SystemRoot\System32\tar.exe" -xzf $tgz -C $work
if ($LASTEXITCODE) { Fail "could not unpack $File" }
foreach ($f in 'tor\tor.exe', 'data\geoip', 'data\geoip6', 'docs\tor.txt') {
  if (-not (Test-Path (Join-Path $work $f))) { Fail "$f is missing from $File" }
}
$stage = "$Out.new-$PID"
Remove-Item $stage -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force (Join-Path $stage 'licenses') | Out-Null
Copy-Item (Join-Path $work 'tor\tor.exe'), (Join-Path $work 'data\geoip'), (Join-Path $work 'data\geoip6') $stage
# The very file that is packed must run.
$ver = (& (Join-Path $stage 'tor.exe') --version | Select-Object -First 1)
if ($ver -notmatch '^Tor version ') { Remove-Item $stage -Recurse -Force; Fail "tor.exe does not run: $ver" }
foreach ($l in 'tor', 'openssl', 'libevent', 'zlib') {
  $src = Join-Path $work "docs\$l.txt"
  if (Test-Path $src) { Copy-Item $src (Join-Path $stage 'licenses') }
}
Set-Content -Encoding ASCII (Join-Path $stage 'VERSION.txt') @"
$ver
Tor Expert Bundle $Version for Windows x86_64 (tor.exe, geoip, geoip6; pluggable transports left out)
$Base/$File
SHA-256 $Sha256
Tor is free software under the 3-clause BSD license: licenses\tor.txt. Built into tor.exe: OpenSSL, libevent, zlib (licenses\).
https://www.torproject.org/
"@
Remove-Item $Out -Recurse -Force -ErrorAction SilentlyContinue
Move-Item $stage $Out
Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
$size = (Get-ChildItem $Out -Recurse -File | Measure-Object Length -Sum).Sum
Say "$ver -> $Out ($([math]::Round($size / 1MB, 1)) MB)"
