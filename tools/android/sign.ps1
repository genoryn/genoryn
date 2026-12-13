param(
    [ValidateSet('DirectApk', 'PlayBundle')][string]$Artifact = 'DirectApk',
    [string]$UnsignedApk = '',
    [string]$UnsignedBundle = '',
    [string]$SdkRoot = $env:ANDROID_HOME,
    [string]$JavaRoot = $env:JAVA_HOME
)
# Local Windows signing only. Never prints passwords, reads a release private key,
# publishes, installs an APK, or replaces an existing release stage/signing identity.
$ErrorActionPreference = 'Stop'
if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) { throw 'Android signing must run as this Windows user on this PC.' }
$repo = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$version = [regex]::Match((Get-Content -LiteralPath (Join-Path $repo 'Cargo.toml') -Raw), '(?m)^version = "(\d+\.\d+\.\d+)"').Groups[1].Value
if (-not $version) { throw 'Missing workspace version.' }
$parts = $version.Split('.') | ForEach-Object { [long]$_ }
if ($parts[1] -ge 1000 -or $parts[2] -ge 1000) { throw 'Version components exceed Android versionCode encoding.' }
$versionCode = $parts[0] * 1000000 + $parts[1] * 1000 + $parts[2]
if ($versionCode -le 0 -or $versionCode -gt 2100000000) { throw 'Android versionCode out of range.' }

function Assert-WorkspacePath([string]$Path) {
    $absolute = [IO.Path]::GetFullPath($Path)
    if (-not $absolute.StartsWith($repo + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) { throw 'Signing paths must stay inside this checkout.' }
    $ancestor = $absolute
    while ($ancestor -and $ancestor.Length -ge $repo.Length) {
        if (Test-Path -LiteralPath $ancestor) {
            if ((Get-Item -LiteralPath $ancestor -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Signing paths must not pass through links or junctions.' }
        }
        $ancestor = [IO.Path]::GetDirectoryName($ancestor)
    }
    return $absolute
}

$stageName = if ($Artifact -eq 'PlayBundle') { 'android-play' } else { 'android' }
$stage = Assert-WorkspacePath (Join-Path $repo "target/release-$version/$stageName")
if (Test-Path -LiteralPath $stage) { throw "Refusing to overwrite existing Android release stage: $stage" }
if ($Artifact -eq 'PlayBundle') {
    if (-not $UnsignedBundle) { $UnsignedBundle = Join-Path $repo 'apps/krypton-android/app/build/outputs/bundle/playRelease/app-play-release.aab' }
    $UnsignedBundle = Assert-WorkspacePath $UnsignedBundle
    if (-not (Test-Path -LiteralPath $UnsignedBundle -PathType Leaf)) { throw 'Build the unsigned Play Release bundle before signing.' }
} else {
    if (-not $UnsignedApk) { $UnsignedApk = Join-Path $repo 'apps/krypton-android/app/build/outputs/apk/direct/release/app-direct-release-unsigned.apk' }
    $UnsignedApk = Assert-WorkspacePath $UnsignedApk
    if (-not (Test-Path -LiteralPath $UnsignedApk -PathType Leaf)) { throw 'Build the unsigned direct release APK before signing.' }
}
if (-not $SdkRoot) { $SdkRoot = Join-Path $env:LOCALAPPDATA 'Android/Sdk' }
if (-not $JavaRoot -or -not (Test-Path -LiteralPath (Join-Path $JavaRoot 'bin/keytool.exe') -PathType Leaf)) { $JavaRoot = 'C:/Program Files/Android/Android Studio/jbr' }
$aapt = Join-Path $SdkRoot 'build-tools/36.0.0/aapt.exe'
$zipalign = Join-Path $SdkRoot 'build-tools/36.0.0/zipalign.exe'
$apksigner = Join-Path $SdkRoot 'build-tools/36.0.0/apksigner.bat'
$keytool = Join-Path $JavaRoot 'bin/keytool.exe'
$jarsigner = Join-Path $JavaRoot 'bin/jarsigner.exe'
foreach ($tool in @($aapt, $zipalign, $apksigner, $keytool, $jarsigner)) {
    if (-not (Test-Path -LiteralPath $tool -PathType Leaf)) { throw 'Install Android build-tools 36.0.0 and JDK 17 or newer.' }
}
if ($Artifact -eq 'PlayBundle') {
    & python (Join-Path $PSScriptRoot 'verify_play_bundle.py') $UnsignedBundle
} else {
    & python (Join-Path $PSScriptRoot 'verify_apk.py') $UnsignedApk --aapt $aapt --version $version --version-code $versionCode
}
if ($LASTEXITCODE -ne 0) { throw 'Unsigned artifact release validation failed; no signing key was accessed.' }

$keyDirectory = Assert-WorkspacePath (Join-Path $repo '.local/android-signing')
$keystore = Assert-WorkspacePath (Join-Path $keyDirectory 'genoryn-android.jks')
$passwordFile = Assert-WorkspacePath (Join-Path $keyDirectory 'password.dpapi')
$fingerprintFile = Assert-WorkspacePath (Join-Path $keyDirectory 'certificate.sha256')
& git -C $repo check-ignore --quiet --no-index -- '.local/android-signing/genoryn-android.jks'
if ($LASTEXITCODE -ne 0) { throw 'Signing directory must be gitignored.' }
$identity = [Security.Principal.WindowsIdentity]::GetCurrent().User
$systemSid = [Security.Principal.SecurityIdentifier]::new('S-1-5-18')
function Assert-PrivatePath([string]$Path) {
    # The permanent identity was created with a private DACL. Signing verifies it;
    # it never rewrites ownership/SACLs or requires SeSecurityPrivilege.
    $acl = Get-Acl -LiteralPath $Path
    if (-not $acl.AreAccessRulesProtected -or $acl.GetOwner([Security.Principal.SecurityIdentifier]).Value -ne $identity.Value) { throw 'Android signing identity permissions or owner changed.' }
    $ownerFullControl = $false
    foreach ($rule in $acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier])) {
        if ($rule.AccessControlType -ne [Security.AccessControl.AccessControlType]::Allow) { continue }
        if ($rule.IdentityReference.Value -notin @($identity.Value, $systemSid.Value)) { throw 'Android signing identity grants access outside this user and SYSTEM.' }
        if ($rule.IdentityReference.Value -eq $identity.Value -and ($rule.FileSystemRights -band [Security.AccessControl.FileSystemRights]::FullControl) -eq [Security.AccessControl.FileSystemRights]::FullControl) { $ownerFullControl = $true }
    }
    if (-not $ownerFullControl) { throw 'Android signing identity owner access is incomplete.' }
}
if (-not (Test-Path -LiteralPath $keyDirectory -PathType Container)) { throw 'Permanent Android signing directory is missing. Recover it; never regenerate the identity.' }
Assert-PrivatePath $keyDirectory
$lockPath = Assert-WorkspacePath (Join-Path $keyDirectory 'signing.lock')
$lock = [IO.File]::Open($lockPath, [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
$passwordVariable = 'GENORYN_ANDROID_SIGNING_PASSWORD_' + [guid]::NewGuid().ToString('N')
$oldJava = $env:JAVA_HOME
$plainPassword = $null
$securePassword = $null
$bstr = [IntPtr]::Zero
try {
    $env:JAVA_HOME = $JavaRoot
    $hasKey = Test-Path -LiteralPath $keystore -PathType Leaf
    $hasPassword = Test-Path -LiteralPath $passwordFile -PathType Leaf
    $hasFingerprint = Test-Path -LiteralPath $fingerprintFile -PathType Leaf
    if (-not ($hasKey -and $hasPassword -and $hasFingerprint)) { throw 'The permanent Android signing identity is missing or incomplete. Recover it locally; never regenerate it.' }
    Assert-PrivatePath $keystore
    Assert-PrivatePath $passwordFile
    $securePassword = Get-Content -LiteralPath $passwordFile -Raw | ConvertTo-SecureString
    $bstr = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($securePassword)
    $plainPassword = [Runtime.InteropServices.Marshal]::PtrToStringBSTR($bstr)
    [Environment]::SetEnvironmentVariable($passwordVariable, $plainPassword, 'Process')
    # Fresh stage only; failures leave evidence for review instead of deleting files.
    New-Item -ItemType Directory -Path $stage | Out-Null
    $certificate = Join-Path $stage 'signer-public.cer'
    $certificateOutput = & $keytool -exportcert -keystore $keystore -alias genoryn-android -storepass:env $passwordVariable -file $certificate 2>&1
    if ($LASTEXITCODE -ne 0) { throw 'Could not export the public Android signer certificate.' }
    $fingerprint = (Get-FileHash -LiteralPath $certificate -Algorithm SHA256).Hash.ToLowerInvariant()
    $cert = [Security.Cryptography.X509Certificates.X509Certificate2]::new($certificate)
    $rsa = [Security.Cryptography.X509Certificates.RSACertificateExtensions]::GetRSAPublicKey($cert)
    try {
        if (-not $rsa -or $rsa.KeySize -lt 3072 -or $cert.SignatureAlgorithm.Value -ne '1.2.840.113549.1.1.11' -or $cert.NotAfter -lt (Get-Date).AddYears(1)) { throw 'Unexpected Android signing certificate parameters or validity.' }
    } finally { if ($rsa) { $rsa.Dispose() }; $cert.Dispose() }
    $pinnedFingerprint = (Get-Content -LiteralPath (Join-Path $repo 'docs/android-signing-certificate.sha256') -Raw).Trim().ToLowerInvariant()
    if ($fingerprint -ne $pinnedFingerprint -or (Get-Content -LiteralPath $fingerprintFile -Raw).Trim().ToLowerInvariant() -ne $fingerprint) {
        throw 'Android signer identity changed; refusing to sign.'
    }
    if ($Artifact -eq 'PlayBundle') {
        $signedBundle = Join-Path $stage 'signed.aab'
        $bundleSignOutput = & $jarsigner '-J-Duser.language=en' -keystore $keystore -storepass:env $passwordVariable -keypass:env $passwordVariable -signedjar $signedBundle -sigalg SHA256withRSA -digestalg SHA-256 $UnsignedBundle genoryn-android 2>&1
        if ($LASTEXITCODE -ne 0) { throw 'Play bundle signing failed.' }
        [Environment]::SetEnvironmentVariable($passwordVariable, $null, 'Process')
        $bundleVerification = @(& $jarsigner '-J-Duser.language=en' -verify -verbose -certs $signedBundle 2>&1)
        if ($LASTEXITCODE -ne 0 -or ($bundleVerification -join "`n") -notmatch 'jar verified\.') { throw 'Play bundle signature verification failed.' }
        Add-Type -AssemblyName System.Security.Cryptography.Pkcs
        $archive = [IO.Compression.ZipFile]::OpenRead($signedBundle)
        try {
            $blocks = @($archive.Entries | Where-Object FullName -Match '^META-INF/[^/]+\.RSA$')
            if ($blocks.Count -ne 1) { throw 'Expected exactly one Play bundle signer.' }
            $reader = $blocks[0].Open()
            $memory = [IO.MemoryStream]::new()
            try { $reader.CopyTo($memory); $signatureBytes = $memory.ToArray() }
            finally { $reader.Dispose(); $memory.Dispose() }
            $cms = [Security.Cryptography.Pkcs.SignedCms]::new()
            $cms.Decode($signatureBytes)
            if ($cms.SignerInfos.Count -ne 1 -or -not $cms.SignerInfos[0].Certificate) { throw 'Play bundle signer certificate missing.' }
            $hashAlgorithm = [Security.Cryptography.SHA256]::Create()
            try { $bundleFingerprint = ([BitConverter]::ToString($hashAlgorithm.ComputeHash($cms.SignerInfos[0].Certificate.RawData))).Replace('-', '').ToLowerInvariant() }
            finally { $hashAlgorithm.Dispose() }
            if ($bundleFingerprint -ne $fingerprint) { throw 'Play bundle signer differs from the permanent Android identity.' }
        } finally { $archive.Dispose() }
        & python (Join-Path $PSScriptRoot 'verify_play_bundle.py') $signedBundle
        if ($LASTEXITCODE -ne 0) { throw 'Signed Play bundle release validation failed.' }
        $output = Join-Path $stage 'out'
        New-Item -ItemType Directory -Path $output | Out-Null
        $versionedBundle = Join-Path $output "genoryn-krypton-$version-play.aab"
        Copy-Item -LiteralPath $signedBundle -Destination $versionedBundle
        [ordered]@{ version = $version; version_code = $versionCode; package = 'io.genoryn.wallet'; distribution = 'play'; certificate_sha256 = $fingerprint; bundle_sha256 = (Get-FileHash -LiteralPath $versionedBundle -Algorithm SHA256).Hash.ToLowerInvariant(); new_identity = $false } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $stage 'signing-report.json') -Encoding utf8
        Write-Output "Play upload bundle verified: $output"
        Write-Output "Public signer SHA-256: $fingerprint"
        return
    }
    $aligned = Join-Path $stage 'aligned-unsigned.apk'
    & $zipalign -P 16 4 $UnsignedApk $aligned
    if ($LASTEXITCODE -ne 0) { throw 'APK alignment failed.' }
    $signed = Join-Path $stage 'signed.apk'
    & $apksigner sign --ks $keystore --ks-key-alias genoryn-android --ks-pass "env:$passwordVariable" --key-pass "env:$passwordVariable" --min-sdk-version 28 --v1-signing-enabled false --v2-signing-enabled true --v3-signing-enabled true --v4-signing-enabled false --out $signed $aligned
    if ($LASTEXITCODE -ne 0) { throw 'APK signing failed.' }
    [Environment]::SetEnvironmentVariable($passwordVariable, $null, 'Process')
    $verification = @(& $apksigner verify --min-sdk-version 28 --verbose --print-certs $signed 2>&1)
    if ($LASTEXITCODE -ne 0) { throw 'Signed APK signature verification failed.' }
    $verificationText = $verification -join "`n"
    $signerMatch = [regex]::Match($verificationText, '(?m)^Signer #1 certificate SHA-256 digest: ([a-fA-F0-9]{64})\s*$')
    # On API 28+ apksigner verifies v3 in preference to v2, so its v2 line may be false.
    if (-not $signerMatch.Success -or $signerMatch.Groups[1].Value.ToLowerInvariant() -ne $fingerprint -or $verificationText -notmatch 'Number of signers: 1(?:\s|$)' -or $verificationText -notmatch 'Verified using v3 scheme[^\r\n]*: true') { throw 'APK signer or signature scheme does not match the pinned identity.' }
    & $zipalign -c -P 16 4 $signed
    if ($LASTEXITCODE -ne 0) { throw 'Signed APK failed 16 KiB ZIP alignment verification.' }
    & python (Join-Path $PSScriptRoot 'verify_apk.py') $signed --aapt $aapt --version $version --version-code $versionCode
    if ($LASTEXITCODE -ne 0) { throw 'Signed APK release validation failed.' }
    $output = Join-Path $stage 'out'
    New-Item -ItemType Directory -Path $output | Out-Null
    $versioned = Join-Path $output "genoryn-krypton-$version-android.apk"
    $stable = Join-Path $output 'genoryn-krypton-android.apk'
    Copy-Item -LiteralPath $signed -Destination $versioned
    Copy-Item -LiteralPath $signed -Destination $stable
    $apkHash = (Get-FileHash -LiteralPath $versioned -Algorithm SHA256).Hash.ToLowerInvariant()
    if ((Get-FileHash -LiteralPath $stable -Algorithm SHA256).Hash.ToLowerInvariant() -ne $apkHash) { throw 'Stable Android alias differs from the versioned APK.' }
    [ordered]@{ version = $version; version_code = $versionCode; package = 'io.genoryn.wallet'; abis = @('arm64-v8a', 'x86_64'); certificate_sha256 = $fingerprint; apk_sha256 = $apkHash; unsigned_sha256 = (Get-FileHash -LiteralPath $UnsignedApk -Algorithm SHA256).Hash.ToLowerInvariant(); new_identity = $false } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $stage 'signing-report.json') -Encoding utf8
    Write-Output "Android release verified: $output"
    Write-Output "Public signer SHA-256: $fingerprint"
} finally {
    [Environment]::SetEnvironmentVariable($passwordVariable, $null, 'Process')
    $plainPassword = $null
    $keyOutput = $null
    $certificateOutput = $null
    $bundleSignOutput = $null
    if ($bstr -ne [IntPtr]::Zero) { [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($bstr) }
    if ($securePassword) { $securePassword.Dispose() }
    $env:JAVA_HOME = $oldJava
    $lock.Dispose()
}
