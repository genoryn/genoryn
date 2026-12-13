param(
    [string]$UnsignedApk = '',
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

$stage = Assert-WorkspacePath (Join-Path $repo "target/release-$version/android")
if (Test-Path -LiteralPath $stage) { throw "Refusing to overwrite existing Android release stage: $stage" }
if (-not $UnsignedApk) { $UnsignedApk = Join-Path $repo 'apps/krypton-android/app/build/outputs/apk/release/app-release-unsigned.apk' }
$UnsignedApk = Assert-WorkspacePath $UnsignedApk
if (-not (Test-Path -LiteralPath $UnsignedApk -PathType Leaf)) { throw 'Build the unsigned release APK before signing.' }
if (-not $SdkRoot) { $SdkRoot = Join-Path $env:LOCALAPPDATA 'Android/Sdk' }
if (-not $JavaRoot -or -not (Test-Path -LiteralPath (Join-Path $JavaRoot 'bin/keytool.exe') -PathType Leaf)) { $JavaRoot = 'C:/Program Files/Android/Android Studio/jbr' }
$aapt = Join-Path $SdkRoot 'build-tools/36.0.0/aapt.exe'
$zipalign = Join-Path $SdkRoot 'build-tools/36.0.0/zipalign.exe'
$apksigner = Join-Path $SdkRoot 'build-tools/36.0.0/apksigner.bat'
$keytool = Join-Path $JavaRoot 'bin/keytool.exe'
foreach ($tool in @($aapt, $zipalign, $apksigner, $keytool)) {
    if (-not (Test-Path -LiteralPath $tool -PathType Leaf)) { throw 'Install Android build-tools 36.0.0 and JDK 17 or newer.' }
}
& python (Join-Path $PSScriptRoot 'verify_apk.py') $UnsignedApk --aapt $aapt --version $version --version-code $versionCode
if ($LASTEXITCODE -ne 0) { throw 'Unsigned APK release validation failed; no signing key was accessed.' }

$keyDirectory = Assert-WorkspacePath (Join-Path $repo '.local/android-signing')
$keystore = Assert-WorkspacePath (Join-Path $keyDirectory 'genoryn-android.jks')
$passwordFile = Assert-WorkspacePath (Join-Path $keyDirectory 'password.dpapi')
$fingerprintFile = Assert-WorkspacePath (Join-Path $keyDirectory 'certificate.sha256')
& git -C $repo check-ignore --quiet --no-index -- '.local/android-signing/genoryn-android.jks'
if ($LASTEXITCODE -ne 0) { throw 'Signing directory must be gitignored.' }
$identity = [Security.Principal.WindowsIdentity]::GetCurrent().User
$systemSid = [Security.Principal.SecurityIdentifier]::new('S-1-5-18')
function Protect-PrivatePath([string]$Path, [bool]$Directory) {
    $acl = if ($Directory) { [Security.AccessControl.DirectorySecurity]::new() } else { [Security.AccessControl.FileSecurity]::new() }
    $acl.SetOwner($identity)
    $acl.SetAccessRuleProtection($true, $false)
    foreach ($sid in @($identity, $systemSid)) {
        $inherit = if ($Directory) { [Security.AccessControl.InheritanceFlags]'ContainerInherit, ObjectInherit' } else { [Security.AccessControl.InheritanceFlags]::None }
        $rule = [Security.AccessControl.FileSystemAccessRule]::new($sid, [Security.AccessControl.FileSystemRights]::FullControl,
            $inherit, [Security.AccessControl.PropagationFlags]::None, [Security.AccessControl.AccessControlType]::Allow)
        $acl.AddAccessRule($rule)
    }
    Set-Acl -LiteralPath $Path -AclObject $acl
}
New-Item -ItemType Directory -Path $keyDirectory -Force | Out-Null
Protect-PrivatePath $keyDirectory $true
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
    $newKey = -not ($hasKey -or $hasPassword -or $hasFingerprint)
    if (-not $newKey -and -not ($hasKey -and $hasPassword -and $hasFingerprint)) { throw 'Incomplete existing signing identity. Recover it locally; never regenerate it.' }
    if ($newKey) {
        if (@(Get-ChildItem -LiteralPath $keyDirectory -Force | Where-Object Name -ne 'signing.lock').Count) { throw 'Unknown existing signing files; refusing to create another identity.' }
        $random = [byte[]]::new(48)
        $generator = [Security.Cryptography.RandomNumberGenerator]::Create()
        try { $generator.GetBytes($random); $plainPassword = [Convert]::ToBase64String($random) }
        finally { [Array]::Clear($random, 0, $random.Length); $generator.Dispose() }
        $securePassword = ConvertTo-SecureString $plainPassword -AsPlainText -Force
        $protectedPassword = ConvertFrom-SecureString $securePassword
        $stream = [IO.File]::Open($passwordFile, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
        try { $encoded = [Text.Encoding]::ASCII.GetBytes($protectedPassword); $stream.Write($encoded, 0, $encoded.Length); $stream.Flush($true) }
        finally { $stream.Dispose() }
        Protect-PrivatePath $passwordFile $false
    } else {
        Protect-PrivatePath $keystore $false
        Protect-PrivatePath $passwordFile $false
        $securePassword = Get-Content -LiteralPath $passwordFile -Raw | ConvertTo-SecureString
        $bstr = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($securePassword)
        $plainPassword = [Runtime.InteropServices.Marshal]::PtrToStringBSTR($bstr)
    }
    [Environment]::SetEnvironmentVariable($passwordVariable, $plainPassword, 'Process')
    if ($newKey) {
        $keyOutput = & $keytool -genkeypair -keystore $keystore -storetype JKS -alias genoryn-android -keyalg RSA -keysize 3072 -sigalg SHA256withRSA -validity 36500 -dname 'CN=Genoryn Android, O=Genoryn Krypton' -storepass:env $passwordVariable -keypass:env $passwordVariable -noprompt 2>&1
        if ($LASTEXITCODE -ne 0) { throw 'Android key generation failed. Preserve existing files for local recovery.' }
        Protect-PrivatePath $keystore $false
    }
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
    if ($newKey) {
        $stream = [IO.File]::Open($fingerprintFile, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
        try { $encoded = [Text.Encoding]::ASCII.GetBytes($fingerprint + "`n"); $stream.Write($encoded, 0, $encoded.Length); $stream.Flush($true) }
        finally { $stream.Dispose() }
        Protect-PrivatePath $fingerprintFile $false
    } elseif ((Get-Content -LiteralPath $fingerprintFile -Raw).Trim().ToLowerInvariant() -ne $fingerprint) {
        throw 'Android signer identity changed; refusing to sign.'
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
    if (-not $signerMatch.Success -or $signerMatch.Groups[1].Value.ToLowerInvariant() -ne $fingerprint -or $verificationText -notmatch 'Number of signers: 1(?:\s|$)' -or $verificationText -notmatch 'Verified using v2 scheme[^\r\n]*: true' -or $verificationText -notmatch 'Verified using v3 scheme[^\r\n]*: true') { throw 'APK signer or signature schemes do not match the pinned identity.' }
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
    [ordered]@{ version = $version; version_code = $versionCode; package = 'io.genoryn.wallet'; abis = @('arm64-v8a', 'x86_64'); certificate_sha256 = $fingerprint; apk_sha256 = $apkHash; unsigned_sha256 = (Get-FileHash -LiteralPath $UnsignedApk -Algorithm SHA256).Hash.ToLowerInvariant(); new_identity = $newKey } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $stage 'signing-report.json') -Encoding utf8
    Write-Output "Android release verified: $output"
    Write-Output "Public signer SHA-256: $fingerprint"
} finally {
    [Environment]::SetEnvironmentVariable($passwordVariable, $null, 'Process')
    $plainPassword = $null
    $keyOutput = $null
    $certificateOutput = $null
    if ($bstr -ne [IntPtr]::Zero) { [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($bstr) }
    if ($securePassword) { $securePassword.Dispose() }
    $env:JAVA_HOME = $oldJava
    $lock.Dispose()
}
