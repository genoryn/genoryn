param(
    [Parameter(Mandatory = $true)][ValidatePattern('^[0-9a-f]{40}$')][string]$SourceCommit,
    [string]$LinuxOutDirectory = '',
    [switch]$AssembleOnly,
    [switch]$SignOnly
)
# Artifacts/signatures only. Never deploys, installs, publishes, edits Git refs,
# regenerates a key, stops a process, or runs the old all-in-one release script.
$ErrorActionPreference = 'Stop'
if ($AssembleOnly -and $SignOnly) { throw 'Choose AssembleOnly or SignOnly, not both.' }
$repo = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
function Git-Text([string[]]$Arguments) {
    $result = @(& git -C $repo @Arguments 2>&1)
    if ($LASTEXITCODE -ne 0) { throw 'Source verification Git command failed.' }
    return ($result -join "`n").Trim()
}
function Target-Path([string]$Path) {
    $absolute = [IO.Path]::GetFullPath($Path)
    $target = [IO.Path]::GetFullPath((Join-Path $repo 'target'))
    if (-not $absolute.StartsWith($target + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) { throw 'Release paths must remain inside this checkout target directory.' }
    $ancestor = $absolute
    while ($ancestor -and $ancestor.Length -ge $target.Length) {
        if ((Test-Path -LiteralPath $ancestor) -and ((Get-Item -LiteralPath $ancestor -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'Release paths cannot pass through links or junctions.' }
        $ancestor = [IO.Path]::GetDirectoryName($ancestor)
    }
    return $absolute
}
function Hash([string]$Path) { return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant() }
if ((Git-Text @('rev-parse', '--verify', 'HEAD')) -ne $SourceCommit) { throw 'HEAD must equal the explicit source commit.' }
if ((Git-Text @('rev-parse', '--verify', 'refs/heads/main')) -ne $SourceCommit) { throw 'Local main must already be fast-forwarded to the tested source commit.' }
if (Git-Text @('status', '--porcelain=v1', '--untracked-files=normal')) { throw 'Commit all intended tracked/nonignored work through the project commit script before finalizing.' }
$manifest = Get-Content -LiteralPath (Join-Path $repo 'Cargo.toml') -Raw
$version = [regex]::Match($manifest, '(?m)^version = "(\d+\.\d+\.\d+)"').Groups[1].Value
if ($version -ne '1.0.86') { throw 'This reviewed finalization script is scoped to release 1.0.86.' }
if ((Git-Text @('show', "${SourceCommit}:Cargo.toml")) -ne $manifest.Replace("`r`n", "`n").Trim()) { throw 'Workspace version manifest does not match the source commit.' }
$base = Git-Text @('rev-parse', '--verify', '6e7598c^{commit}')
$protected = @('crates/krypton-crypto', 'crates/krypton-zk', 'crates/krypton-pow', 'crates/krypton-core', 'crates/krypton-store',
    'crates/krypton-light', 'crates/krypton-wallet-core', 'crates/krypton-p2p', 'crates/krypton-swap', 'crates/krypton-assets',
    'crates/krypton-web', 'crates/krypton-sdk', 'apps/kryptond', 'apps/krypton-miner', 'apps/krypton-wallet-cli',
    'apps/krypton-release', 'docs/spec', 'docs/release-key.pub', 'deploy', 'integrations/hiveos', 'design/assets/tokens.css')
# Only reviewed blobs may differ from the protected baseline. For 1.0.84
# the web deployment files match 3521610. The incremental reader and its
# compatibility tests match cc22bf8. Node, miner and public keys stay pinned.
# The four wallet pricing files below match the reviewed 32753a1 source.
# Only the client-side follower and Quick Swap calculations change.
$reviewed = @{
    'crates/krypton-web/src/exchange/board/quick.rs' = '1e094d49646bd2823f15d349342126c629d5b8bb'
    'crates/krypton-swap/src/board/follower.rs' = 'e7e7c63bbba392851028196e846dc199c874843a'
    'crates/krypton-swap/src/board.rs' = '3c9a87e0e01dc0334859b594ef4e4936fd5154bc'
    'deploy/caddy/exchange.caddy' = 'c46ab1edacff32997282ebf5838a98cfcc22498f'
    'deploy/exchange/balance.test.mjs' = '1e50d4a8cbc7c27ec0cbf9ae398b6957a27123f8'
    'deploy/exchange/genoryn-board.service' = 'dcd027f7fc8459274d5f8c4ea6f61019b41c5d35'
    'deploy/exchange/snapshot.py' = 'dbcc6b777d6a935b21c520ada71ae38d1ac32d4b'
    'deploy/exchange/studies.test.mjs' = '5df61a9a09d3d923ed795beea6495f05bfafcab7'
    'deploy/exchange/terminal.test.mjs' = '12360fc58d657c97216a0baeecc33f2343a0bf20'
    'deploy/exchange/test_snapshot.py' = '5325db40237e2c862c6d09d209041dcfae518ace'
    'crates/krypton-zk/Cargo.toml' = '021da2bd67cb92da42a570d1605192aa83550604'
    'crates/krypton-zk/src/lib.rs' = '2b46ead4b76a5d5331d84215d6bbd7931d9d964f'
    'crates/krypton-zk/src/prover.rs' = '682b08b19b4812e438298bff715ad40665653e96'
    'crates/krypton-zk/src/prover/tests.rs' = '65cfe89b745b44e58bda48d2d8a7c5b8da46a017'
    'crates/krypton-zk/src/reader.rs' = 'e8dce3c10af0c54ab9873db64696bb3bba947869'
    'deploy/nginx/genoryn.net.conf' = '4c593bb0cac576be64ab7472ac52059cb48a4e4d'
    'deploy/systemd/genoryn-seed.service' = 'f661da76b87301acbfa6ec39620b941acf1d680b'
    'deploy/caddy/portals.caddy' = 'c58cc09c3a1de7ccb21c7c7cab5583349a2b3411'
    'deploy/caddy/genoryn.io.caddy' = 'd3f8f2a91d04b3cdf81a3f0a6a55fa13280f30d5'
    'crates/krypton-web/src/exchange/board/mod.rs' = '53c0a13d64db0f56546f844bff3d7086d9d606e9'
    'crates/krypton-wallet-core/src/tests.rs' = '8c73289ea84c3c4ae5b85a6ba6cd7cfca51026c0'
    'apps/krypton-release/src/lib.rs' = '3d5b7129a898589379094373fef01cebb303af09'
    'apps/krypton-release/src/main.rs' = 'e153a7288378b7101db5f82ae9c180d089c43268'
    'crates/krypton-light/src/client.rs' = '308416528b3e6a1a1d3a93cb7a1c40e6429cd85f'
    'crates/krypton-light/src/lib.rs' = '938d81f1d2e6dec29c68c799678ebf44fc0643a5'
    'crates/krypton-light/src/public_reads.rs' = '3d74a9f07f1b4ab692376ba13e9aa72802114eed'
    'crates/krypton-wallet-core/src/lib.rs' = '47236a86bd61d72aa300143b4d6cf68e4781ae53'
    'crates/krypton-wallet-core/src/tests/resend.rs' = '3f6efb8a84abff60865cb3fd1de4c36a8136561b'
    'integrations/hiveos/README.md' = 'b240cecff4673eb0d9e7224b6159b95bb95cc971'
    'docs/macos-release-key.pub' = '89279d9751f07623775a17f3fd8e0e270b51cb80'
    'release/macos/1.0.79/SHA256SUMS-macOS' = 'ede61d99192aa10b04515806e9b8aff11390ced3'
    'release/macos/1.0.79/SHA256SUMS-macOS.sig' = '2fed298077d1b71084e644026860a33fc9b9007e'
}
foreach ($path in $reviewed.Keys) {
    if ((Git-Text @('ls-tree', $SourceCommit, '--', $path)) -cne "100644 blob $($reviewed[$path])`t$path") {
        throw "Unexpected reviewed file or mode: $path"
    }
}
$changed = Git-Text (@('diff', '--no-renames', '--name-only', $base, $SourceCommit, '--') + $protected)
foreach ($path in ($changed -split '\r?\n')) {
    if ($path -and $reviewed.Keys -cnotcontains $path) { throw "Unexpected protected change since 6e7598c: $path" }
}
$tree = Git-Text @('ls-tree', '-r', '--name-only', $SourceCommit)
if ($tree -match '(?im)(^|/)(\.local/|target/|\.env(?:\.|$)|[^/]*(?:RECOVERY-PHRASE|SECRET\.hex)[^/]*$)|\.(?:dpapi|jks|keystore)$') { throw 'Source archive contains a prohibited private/generated path.' }
$releaseRoot = Target-Path (Join-Path $repo "target/release-$version")
$final = Target-Path (Join-Path $releaseRoot 'final')
$out = Target-Path (Join-Path $final 'out')
$signer = Target-Path (Join-Path $repo 'target/release/krypton-release.exe')
if (-not (Test-Path -LiteralPath $signer -PathType Leaf)) { throw 'Build the reviewed release verification tool first.' }
$publicKey = Join-Path $repo 'docs/release-key.pub'
$notesTemplate = Join-Path $repo "release/notes-$version.md"
$notes = Get-Content -LiteralPath $notesTemplate -Raw
if ([regex]::Matches($notes, '\{\{SUMS\}\}').Count -ne 1) { throw 'Release notes require exactly one {{SUMS}} placeholder.' }
$sourceName = "genoryn-krypton-$version-source.tar.gz"
$expected = @("GenorynKrypton-$version-Windows-x64-Setup.exe", "genoryn-krypton-$version-windows-x64-portable.zip", "genoryn-extension-$version.zip",
    "genoryn-krypton-$version-linux-x64.tar.gz", "genoryn-krypton_${version}_amd64.deb", "genoryn-krypton-$version-android.apk",
    'genoryn-krypton-android.apk', "genoryn-krypton-$version-play.aab", $sourceName, 'release-key.pub')
$sums = Join-Path $out 'SHA256SUMS'
$signature = Join-Path $out 'SHA256SUMS.sig'
$assemblyPath = Join-Path $final 'assembly.json'
if (-not $SignOnly) {
    & python (Join-Path $PSScriptRoot 'verify_hiveos.py')
    if ($LASTEXITCODE -ne 0) { throw 'The separate Hive OS installation link or its signed checksum could not be verified.' }
    if (Test-Path -LiteralPath $final) { throw 'Final release stage already exists; use SignOnly for an intact AssembleOnly result.' }
    if (-not $LinuxOutDirectory) { $LinuxOutDirectory = Join-Path $releaseRoot 'linux/out' }
    $LinuxOutDirectory = Target-Path $LinuxOutDirectory
    $windowsOut = Target-Path (Join-Path $releaseRoot 'windows/out')
    $androidOut = Target-Path (Join-Path $releaseRoot 'android/out')
    $playOut = Target-Path (Join-Path $releaseRoot 'android-play/out')
    & python (Join-Path $PSScriptRoot 'verify_final_inputs.py') --version $version --windows-out $windowsOut --linux-out $LinuxOutDirectory --android-out $androidOut --play-out $playOut
    if ($LASTEXITCODE -ne 0) { throw 'Release input evidence verification failed.' }
    $assets = [ordered]@{}
    foreach ($entry in @(@($windowsOut, $expected[0..2]), @($LinuxOutDirectory, $expected[3..4]), @($androidOut, $expected[5..6]), @($playOut, @($expected[7])))) {
        $directory = $entry[0]
        $names = @($entry[1])
        $actual = @(Get-ChildItem -LiteralPath $directory -Force | ForEach-Object { if ($_.PSIsContainer) { throw 'Artifact out directories must contain files only.' }; $_.Name })
        if (@(Compare-Object ($names | Sort-Object) ($actual | Sort-Object)).Count) { throw 'Unexpected or missing artifact in an input out directory.' }
        foreach ($name in $names) {
            $path = Target-Path (Join-Path $directory $name)
            if ($assets.Contains($name) -or (Get-Item -LiteralPath $path).Length -le 0) { throw 'Duplicate or empty release asset.' }
            $assets[$name] = $path
        }
    }
    New-Item -ItemType Directory -Path $out | Out-Null
    foreach ($name in $assets.Keys) { [IO.File]::Copy($assets[$name], (Join-Path $out $name), $false) }
    [IO.File]::Copy($publicKey, (Join-Path $out 'release-key.pub'), $false)
    & git -C $repo archive --format=tar.gz "--prefix=genoryn-krypton-$version/" "--output=$(Join-Path $out $sourceName)" $SourceCommit
    if ($LASTEXITCODE -ne 0) { throw 'Source archive creation failed.' }
    & $signer sums $out | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Release checksum generation failed.' }
    $hashes = [ordered]@{}
    foreach ($name in $expected) { $hashes[$name] = Hash (Join-Path $out $name) }
    [ordered]@{ version = $version; source_commit = $SourceCommit; protected_base = $base; payload_count = $expected.Count; assets = $hashes; manifest_sha256 = (Hash $sums) } | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $assemblyPath -Encoding utf8
    $notes.Replace('{{SUMS}}', (Get-Content -LiteralPath $sums -Raw).TrimEnd()).Replace('{{COMMIT}}', $SourceCommit) | Set-Content -LiteralPath (Join-Path $final "notes-$version.md") -Encoding utf8
}
# Recheck every staged byte immediately before signing, including AssembleOnly resumption.
if (-not (Test-Path -LiteralPath $assemblyPath -PathType Leaf) -or (Test-Path -LiteralPath $signature)) { throw 'Missing assembly evidence or release already signed; refusing to overwrite.' }
$assembly = Get-Content -LiteralPath $assemblyPath -Raw | ConvertFrom-Json
if ($assembly.version -ne $version -or $assembly.source_commit -ne $SourceCommit -or $assembly.protected_base -ne $base -or $assembly.manifest_sha256 -ne (Hash $sums)) { throw 'Assembly evidence does not match this source commit and manifest.' }
$actual = @(Get-ChildItem -LiteralPath $out -Force | ForEach-Object { if ($_.PSIsContainer) { throw 'Unexpected directory in final assets.' }; $_.Name })
if (@(Compare-Object (($expected + 'SHA256SUMS') | Sort-Object) ($actual | Sort-Object)).Count) { throw 'Final asset set differs from the reviewed ten payloads plus manifest.' }
$lines = @(Get-Content -LiteralPath $sums)
if ($lines.Count -ne $expected.Count) { throw 'Incorrect manifest entry count.' }
foreach ($name in $expected) {
    $hash = Hash (Join-Path $out $name)
    if ($assembly.assets.$name -ne $hash -or @($lines | Where-Object { $_ -eq "$hash  $name" }).Count -ne 1) { throw 'A staged release asset differs from the reviewed checksum.' }
}
if ((Hash (Join-Path $out 'genoryn-krypton-android.apk')) -ne (Hash (Join-Path $out "genoryn-krypton-$version-android.apk"))) { throw 'Android stable alias is not byte-identical.' }
if ($AssembleOnly) { Write-Output "Assembled $($expected.Count) reviewed payloads: $out"; Write-Output 'No private key accessed and no signature created.'; return }
$protectedPassword = $null
$bstr = [IntPtr]::Zero
$oldOutputEncoding = $OutputEncoding
try {
    # Authorized local DPAPI process. The hybrid private seed only passes to stdin;
    # it is never written, printed, copied to an artifact or sent over the network.
    $protectedPassword = Get-Content -LiteralPath (Join-Path ([Environment]::GetFolderPath('UserProfile')) 'Downloads/genoryn-ref/launch/secrets/release-key.dpapi') | ConvertTo-SecureString
    $bstr = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($protectedPassword)
    $OutputEncoding = [Text.Encoding]::ASCII
    $signingOutput = [Runtime.InteropServices.Marshal]::PtrToStringBSTR($bstr) | & $signer sign - $sums 2>&1
    if ($LASTEXITCODE -ne 0) { throw 'Local hybrid signing failed; preserve the stage for review.' }
} finally {
    if ($bstr -ne [IntPtr]::Zero) { [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($bstr) }
    if ($protectedPassword) { $protectedPassword.Dispose() }
    $signingOutput = $null
    $OutputEncoding = $oldOutputEncoding
}
$verified = @(& $signer verify $publicKey $sums $signature 2>&1)
if ($LASTEXITCODE -ne 0 -or ($verified -join "`n") -notmatch 'OK: valid ML-DSA-87 \+ SLH-DSA-SHAKE-256s signature') { throw 'Final hybrid release signature verification failed.' }
[ordered]@{ source_commit = $SourceCommit; manifest_sha256 = (Hash $sums); signature_sha256 = (Hash $signature); verification = 'OK: valid ML-DSA-87 + SLH-DSA-SHAKE-256s signature' } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $final 'signature-verification.json') -Encoding utf8
Write-Output 'OK: valid ML-DSA-87 + SLH-DSA-SHAKE-256s signature'
Write-Output "Final release ready for reviewed upload: $out"
