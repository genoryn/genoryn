param(
    [Parameter(Mandatory = $true)][string]$BaselineDirectory,
    [ValidatePattern('^\d+\.\d+\.\d+$')][string]$BaselineVersion = '1.0.71',
    [switch]$SkipBuild,
    [string]$ExtensionZip = ''
)
# Creates artifacts only; does not install, sign, publish, stop services or update a node.
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$version = [regex]::Match((Get-Content -LiteralPath (Join-Path $repo 'Cargo.toml') -Raw), '(?m)^version = "(\d+\.\d+\.\d+)"').Groups[1].Value
if (-not $version) { throw 'Missing workspace version.' }
$stage = Join-Path $repo "target/release-$version/windows"
if (Test-Path -LiteralPath $stage) { throw "Refusing to overwrite existing release stage: $stage" }
$baseline = (Resolve-Path -LiteralPath $BaselineDirectory).Path
Push-Location $repo
$oldPayload = $env:KRYPTON_SETUP_PAYLOAD
try {
    if (-not $SkipBuild) {
        & cargo build --release --locked -p krypton-wallet -p krypton-release
        if ($LASTEXITCODE -ne 0) { throw 'Wallet or verification tool build failed.' }
    }
    & python (Join-Path $PSScriptRoot 'package_wallet.py') --platform windows --baseline-dir $baseline --verifier (Join-Path $repo 'target/release/krypton-release.exe') --baseline-version $BaselineVersion --version $version
    if ($LASTEXITCODE -ne 0) { throw 'Authenticated baseline packaging failed.' }
    $env:KRYPTON_SETUP_PAYLOAD = Join-Path $stage 'payload.zip'
    & cargo build --release --locked -p krypton-setup
    if ($LASTEXITCODE -ne 0) { throw 'Setup build failed.' }
    # Existing installed wallets cap this exact installer download at 80 MiB.
    if ((Get-Item -LiteralPath (Join-Path $repo 'target/release/krypton-setup.exe')).Length -gt 80MB) { throw 'Installer exceeds the existing desktop updater 80 MiB limit.' }
    Copy-Item -LiteralPath (Join-Path $repo 'target/release/krypton-setup.exe') -Destination (Join-Path $stage "out/GenorynKrypton-$version-Windows-x64-Setup.exe")
    if (-not $ExtensionZip) {
        & node (Join-Path $repo 'apps/krypton-extension/build.mjs') --target-dir (Join-Path $repo 'target/ext')
        if ($LASTEXITCODE -ne 0) { throw 'Extension build failed.' }
        $ExtensionZip = Join-Path $repo "apps/krypton-extension/dist/genoryn-extension-$version.zip"
    }
    if ((Split-Path $ExtensionZip -Leaf) -ne "genoryn-extension-$version.zip") { throw 'Expected the release-version mainnet extension ZIP.' }
    Copy-Item -LiteralPath $ExtensionZip -Destination (Join-Path $stage 'out')
    Write-Output "Unsigned artifacts ready for offline signing: $stage/out"
    Write-Output "Unchanged engine evidence: $stage/preserved-binaries.json"
} finally {
    $env:KRYPTON_SETUP_PAYLOAD = $oldPayload
    Pop-Location
}
