#requires -Version 5.1
# Separate project signatures from optional Windows Authenticode signing.
# Run from a trusted, reviewed checkout. The key is kept in the user's Windows
# key store. Verification never opens a private key or executes the package.
[CmdletBinding(DefaultParameterSetName='Verify')]
param(
    [Parameter(Mandatory, ParameterSetName='Initialize')][switch]$Initialize,
    [Parameter(Mandatory, ParameterSetName='Public')][switch]$PublicKey,
    [Parameter(Mandatory, ParameterSetName='Sign')][switch]$Sign,
    [Parameter(Mandatory, ParameterSetName='Verify')][switch]$Verify,
    [Parameter(Mandatory, ParameterSetName='Sign')]
    [Parameter(Mandatory, ParameterSetName='Verify')][string]$Package,
    [Parameter(Mandatory, ParameterSetName='Sign')]
    [ValidatePattern('\A[0-9a-fA-F]{64}\z')][string]$ExpectedSha256,
    [Parameter(ParameterSetName='Sign')]
    [ValidatePattern('\A[0-9a-fA-F]{40}\z')][string]$PublisherThumbprint
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$keyName = 'RustCap.Release.v1'
$provider = [Security.Cryptography.CngProvider]::MicrosoftSoftwareKeyStorageProvider
$format = [Security.Cryptography.CngKeyBlobFormat]::EccPublicBlob
$algorithm = [Security.Cryptography.CngAlgorithm]::ECDsaP256
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))

if ($Initialize -or $PublicKey) {
    if ($Initialize) {
        if ([Security.Cryptography.CngKey]::Exists($keyName, $provider)) {
            throw 'The project key already exists. Use -PublicKey to see its public part.'
        }
        $options = [Security.Cryptography.CngKeyCreationParameters]::new()
        $options.Provider = $provider
        $options.KeyUsage = [Security.Cryptography.CngKeyUsages]::Signing
        $options.ExportPolicy = [Security.Cryptography.CngExportPolicies]::AllowExport
        # No overwrite flag, no plaintext export. Only create on explicit request.
        $key = [Security.Cryptography.CngKey]::Create($algorithm, $keyName, $options)
    } else {
        $key = [Security.Cryptography.CngKey]::Open($keyName, $provider)
    }
    try {
        [Convert]::ToBase64String($key.Export($format))
    } finally { $key.Dispose() }
    return
}

$code = [IO.File]::ReadAllText((Join-Path $root 'rust\src\desktop\updates\verify.ps1'))
$pins = [regex]::Matches($code, '(?m)^\$rustCapXPublicKey = ''([a-zA-Z0-9+/]{96})''\r?$')
if ($pins.Count -ne 1) { throw 'Expected one embedded project key.' }
$pin = $pins[0].Groups[1].Value
$file = Get-Item -LiteralPath $Package
if ($file -isnot [IO.FileInfo] -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
    $file.Name -cnotmatch '\Arustcapx-\d+\.\d+\.\d+-x64-(?:unsigned|signed)-preview\.zip\z') {
    throw 'Expected the portable ZIP produced by the packager.'
}
$sidecar = $file.FullName + '.sig'
$archive = [IO.File]::OpenRead($file.FullName)
try {
    if ($archive.Length -lt 22 -or $archive.Length -gt 64MB) { throw 'Unexpected ZIP size.' }
    $sha = [Security.Cryptography.SHA256]::Create()
    try { $hash = $sha.ComputeHash($archive) } finally { $sha.Dispose() }
    $hex = [BitConverter]::ToString($hash).Replace('-', '').ToLowerInvariant()
    if ($Sign) {
        if ($hex -cne $ExpectedSha256.ToLowerInvariant()) { throw 'Reviewed ZIP digest mismatch.' }
        if (Test-Path -LiteralPath $sidecar) { throw 'A signature already exists. Use -Verify.' }
        $arguments = @('-B', '-X', 'utf8', (Join-Path $PSScriptRoot 'verify_package.py'), $file.FullName)
        if ($PublisherThumbprint) { $arguments += @('--publisher-thumbprint', $PublisherThumbprint) }
        & python @arguments
        if ($LASTEXITCODE -ne 0) { throw 'Package review failed. Nothing signed.' }
        $key = [Security.Cryptography.CngKey]::Open($keyName, $provider)
        try {
            if (![Convert]::ToBase64String($key.Export($format)).Equals($pin)) {
                throw 'This Windows account does not hold the key pinned in RustCapX.'
            }
            $signer = [Security.Cryptography.ECDsaCng]::new($key)
            try { $signature = $signer.SignHash($hash) } finally { $signer.Dispose() }
        } finally { $key.Dispose() }
    } else {
        $inputFile = [IO.File]::OpenRead($sidecar)
        try {
            if ($inputFile.Length -ne 64) { throw 'Unexpected project signature size.' }
            $signature = [byte[]]::new(64)
            if ($inputFile.Read($signature, 0, 64) -ne 64) { throw 'Short project signature.' }
        } finally { $inputFile.Dispose() }
    }

    $public = [Security.Cryptography.CngKey]::Import([Convert]::FromBase64String($pin), $format)
    try {
        $verifier = [Security.Cryptography.ECDsaCng]::new($public)
        try {
            if ($signature.Length -ne 64 -or !$verifier.VerifyHash($hash, $signature)) {
                throw 'Invalid RustCapX project signature.'
            }
        } finally { $verifier.Dispose() }
    } finally { $public.Dispose() }
    if ($Sign) {
        $outputFile = [IO.File]::Open($sidecar, 'CreateNew', 'Write', 'None')
        try { $outputFile.Write($signature, 0, 64) } finally { $outputFile.Dispose() }
    }
    Write-Output "RustCapX project signature verified for $hex  $($file.Name)"
} finally { $archive.Dispose() }
