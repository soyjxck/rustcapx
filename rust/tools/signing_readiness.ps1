#requires -Version 5.1

using namespace System.Security.Cryptography.X509Certificates

<#
.SYNOPSIS
    Checks local prerequisites for signing a RustCapX package. Nothing is signed or built.

.DESCRIPTION
    Exit 0 means that the installed SDK files and at least one possible publisher certificate
    were found. This offline check cannot establish key access, trust or release approval.

.PARAMETER ShowThumbprints
    List the thumbprints of candidates only. Leave this off in shared logs.
#>
[CmdletBinding()]
param([switch]$ShowThumbprints)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Read-PersonalCertificates
{
    $store = [X509Store]::new('My', 'CurrentUser')
    $store.Open('ReadOnly, OpenExistingOnly')
    try { $store.Certificates }
    finally { $store.Close() }
}

function Get-PublisherProblems
{
    # As in package.ps1, require an explicit code signing EKU. HasPrivateKey only reports
    # an association. Do not open the key or build a chain, even with revocation disabled.
    param($Certificate, [DateTime]$Now)

    if (-not $Certificate.HasPrivateKey) { 'no private key associated in this store' }
    if ($Now -lt $Certificate.NotBefore) { 'not yet valid' }
    if ($Now -gt $Certificate.NotAfter) { 'expired' }
    if ($Certificate.Subject -eq $Certificate.Issuer) { 'self-issued (possibly self-signed)' }

    $codeSigning = $false
    foreach ($extension in $Certificate.Extensions)
    {
        if ($extension -is [X509EnhancedKeyUsageExtension])
        {
            foreach ($usage in $extension.EnhancedKeyUsages)
            {
                if ($usage.Value -eq '1.3.6.1.5.5.7.3.3') { $codeSigning = $true }
            }
        }
        if ($extension -is [X509KeyUsageExtension] -and
            -not ($extension.KeyUsages -band [X509KeyUsageFlags]::DigitalSignature))
        {
            'key usage excludes digital signatures'
        }
        if ($extension -is [X509BasicConstraintsExtension] -and $extension.CertificateAuthority)
        {
            'certificate authority certificate'
        }
    }
    if (-not $codeSigning) { 'missing explicit code signing usage' }
}

function Test-SdkItem
{
    # Never follow a link to a share, including in a parent of the registered SDK folder.
    param([string]$Path, [switch]$File)

    try { $attributes = [IO.File]::GetAttributes($Path) }
    catch [IO.FileNotFoundException] { return $false }
    catch [IO.DirectoryNotFoundException] { return $false }
    if ($attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'SDK path contains a link.' }
    return [bool]($attributes -band [IO.FileAttributes]::Directory) -ne $File.IsPresent
}

function Find-SdkSigningTools
{
    # Match Find-SignTool in package.ps1. A newer signtool missing a DLL must not silently
    # fall back to an older SDK. Check only file presence, never signatures or PATH.
    param([string]$KitsRoot)

    if (-not $KitsRoot) { return }
    if ($KitsRoot -notmatch '\A[A-Za-z]:\\' -or [IO.DriveInfo]::new($KitsRoot).DriveType -ne 'Fixed')
    {
        throw 'The registered SDK folder must be local.'
    }
    $path = [IO.Path]::GetFullPath([IO.Path]::Combine($KitsRoot, 'bin'))
    $bin = [IO.Path]::GetPathRoot($path)
    foreach ($part in $path.Substring($bin.Length).Split('\'))
    {
        $bin = [IO.Path]::Combine($bin, $part)
        if (-not (Test-SdkItem $bin)) { return }
    }
    $versions = Get-ChildItem -LiteralPath $bin -Directory |
        Where-Object { $_.Name -match '\A10(\.[0-9]{1,9}){3}\z' } |
        Sort-Object { [Version]$_.Name } -Descending
    foreach ($version in $versions)
    {
        $folder = Join-Path $version.FullName 'x64'
        if (-not (Test-SdkItem $version.FullName) -or -not (Test-SdkItem $folder)) { continue }
        if (-not (Test-SdkItem (Join-Path $folder 'signtool.exe') -File)) { continue }
        $missing = @('mssign32.dll', 'wintrust.dll' | Where-Object { -not (Test-SdkItem (Join-Path $folder $_) -File) })
        return [pscustomobject]@{ Version = $version.Name; Missing = $missing }
    }
}

function Read-SdkSigningTools
{
    $key = 'HKEY_LOCAL_MACHINE\SOFTWARE\WOW6432Node\Microsoft\Windows Kits\Installed Roots'
    Find-SdkSigningTools ([Microsoft.Win32.Registry]::GetValue($key, 'KitsRoot10', $null))
}

function Get-SigningReadiness
{
    param([switch]$ShowThumbprints)

    $lines = @('Offline check only. Key access, signatures, trust and revocation are unchecked. No release approval.')
    $toolsFound = $false
    try
    {
        $sdk = Read-SdkSigningTools
        if (-not $sdk) { $lines += 'No installed x64 SDK signtool.exe found.' }
        elseif ($sdk.Missing.Count) { $lines += "Windows SDK $($sdk.Version) x64 lacks $($sdk.Missing -join ', ')." }
        else
        {
            $lines += "Windows SDK $($sdk.Version) x64 signtool.exe and both companion DLLs are present."
            $toolsFound = $true
        }
    }
    catch { $lines += 'Cannot inspect the SDK. Check its registration and use a local folder without links.' }
    if (-not $toolsFound) { $lines += 'Install or repair Windows SDK Signing Tools for Desktop Apps.' }

    $candidates = @()
    try
    {
        $certificates = @(Read-PersonalCertificates)
        $now = [DateTime]::Now
        $reasons = @{}
        foreach ($certificate in $certificates)
        {
            try { $problems = @(Get-PublisherProblems $certificate $now) }
            catch { $problems = @('unreadable certificate metadata') }
            foreach ($problem in $problems) { $reasons[$problem]++ }
            if (-not $problems.Count) { $candidates += $certificate }
        }
        $lines += "CurrentUser\My   Certificates checked = $($certificates.Count)   Candidates = $($candidates.Count)"
        if ($reasons.Count) { $lines += 'Reasons for exclusion (counts can overlap)' }
        foreach ($reason in ($reasons.Keys | Sort-Object)) { $lines += "  $reason ($($reasons[$reason]))" }
        if ($ShowThumbprints)
        {
            foreach ($candidate in $candidates) { $lines += "Candidate thumbprint $($candidate.Thumbprint)" }
        }
    }
    catch
    {
        $candidates = @()
        $lines += 'Cannot read CurrentUser\My. Check the current Windows account and its personal store.'
    }
    if (-not $candidates.Count)
    {
        $lines += 'Obtain or renew a CA-issued code signing certificate with a key association in CurrentUser\My.'
    }
    elseif (-not $ShowThumbprints) { $lines += 'Use -ShowThumbprints privately to identify candidates.' }
    return [pscustomobject]@{ Lines = $lines; Found = $toolsFound -and $candidates.Count -gt 0 }
}

# Dot-sourcing defines the functions for the offline tests.
if ($MyInvocation.InvocationName -ne '.')
{
    $result = Get-SigningReadiness -ShowThumbprints:$ShowThumbprints
    $result.Lines
    if (-not $result.Found) { exit 1 }
    exit 0
}
