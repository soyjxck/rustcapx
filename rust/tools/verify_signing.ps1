#requires -Version 5.1

<#
.SYNOPSIS
    Checks that the programs in a folder carry a valid, timestamped signature of one publisher.

.DESCRIPTION
    Each program needs a signature inside the file that Windows accepts, made with exactly the
    certificate the caller names, and a timestamp. The certificate has to lead to a root this PC trusts
    and must not be revoked. The script asks the revocation servers and fails without an answer. If one
    program does not pass, it stops with exit code 1 and lists none.

    verify_package.py runs this script for the programs of a ZIP. package.ps1 loads its functions to
    check what signtool did. Nothing here uses a private key, starts a program or changes the PC.

.PARAMETER SignedFolder
    The folder with the programs. Its subfolders are checked too.

.PARAMETER ExpectedThumbprint
    SHA-1 thumbprint of the publisher's certificate, 40 hexadecimal digits. Take it from the publisher
    and never from the package: a package that names its own publisher proves nothing.

.OUTPUTS
    One line of JSON for each program with its file, sha256 and publisher.

.EXAMPLE
    powershell -NoProfile -ExecutionPolicy Bypass -File rust\tools\verify_signing.ps1 -SignedFolder $folder -ExpectedThumbprint $thumbprint
#>
[CmdletBinding()]
param(
    # Dot-sourcing sets these two in the scope of package.ps1. Do not reuse a name from there.
    [string]$SignedFolder,
    [string]$ExpectedThumbprint
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# By its path, because another PowerShell may have put an incompatible module of this name first.
Import-Module (Join-Path $PSHOME 'Modules\Microsoft.PowerShell.Security\Microsoft.PowerShell.Security.psd1')

function ConvertTo-Thumbprint
{
    # The certificate dialog of Windows adds spaces and an invisible character. They are refused and
    # not repaired. An empty value must never pass for "no publisher".
    param([string]$Text)

    if ($Text -notmatch '\A[0-9A-Fa-f]{40}\z')
    {
        throw 'The publisher has to be named by the SHA-1 thumbprint of its certificate, 40 hexadecimal digits without spaces.'
    }
    return $Text.ToUpperInvariant()
}

function Read-Signature
{
    # What Windows says about the signature of a file. It prefers a catalog of this PC to the signature
    # inside the file and does not ask whether the certificate was revoked. The first releases of
    # PowerShell 5 report no timestamp for any file (PowerShell issue 4060). They refuse every program.
    param([string]$Path)

    $signature = Microsoft.PowerShell.Security\Get-AuthenticodeSignature -LiteralPath $Path
    return [pscustomobject]@{
        Status = [string]$signature.Status
        Type = [string]$signature.SignatureType
        Certificate = $signature.SignerCertificate
        IsTimestamped = $null -ne $signature.TimeStamperCertificate
    }
}

function Get-SignatureProblem
{
    # Why the signature of a file does not count as one of the publisher, or nothing.
    param($Signature, [string]$Thumbprint)

    if ($null -eq $Signature.Certificate) { return "carries no usable signature ($($Signature.Status))" }
    if ($Signature.Certificate.Thumbprint -ne $Thumbprint)
    {
        return "is signed with the certificate $($Signature.Certificate.Thumbprint) of " +
            "'$($Signature.Certificate.Subject)' and not with $Thumbprint"
    }
    if ($Signature.Type -ne 'Authenticode') { return 'is signed in a catalog of this PC and not in the file' }
    if ($Signature.Status -ne 'Valid') { return "has a signature that Windows refuses ($($Signature.Status))" }
    if (-not $Signature.IsTimestamped) { return 'has no timestamp, so the signature would expire with the certificate' }
}

function Read-CertificateChain
{
    # The chain of a code signing certificate, with the question about revocation that Read-Signature
    # leaves out. The dates do not count here, because Windows compares them with the timestamp.
    param([System.Security.Cryptography.X509Certificates.X509Certificate2]$Certificate)

    $chain = [System.Security.Cryptography.X509Certificates.X509Chain]::new()
    try
    {
        $chain.ChainPolicy.RevocationMode = 'Online'
        $chain.ChainPolicy.RevocationFlag = 'ExcludeRoot'
        $chain.ChainPolicy.VerificationFlags = 'IgnoreNotTimeValid'
        $chain.ChainPolicy.UrlRetrievalTimeout = [TimeSpan]::FromSeconds(30)
        [void]$chain.ChainPolicy.ApplicationPolicy.Add([System.Security.Cryptography.Oid]::new('1.3.6.1.5.5.7.3.3'))
        $isValid = $chain.Build($Certificate)
        return [pscustomobject]@{
            IsValid = $isValid
            Status = @($chain.ChainStatus | ForEach-Object { [string]$_.Status })
            Thumbprints = @($chain.ChainElements | ForEach-Object { $_.Certificate.Thumbprint })
        }
    }
    finally
    {
        $chain.Dispose()
    }
}

function Get-ChainProblem
{
    # Why a certificate, or what it signed, does not count, or nothing.
    param($Chain)

    if (-not $Chain.IsValid) { return "has no valid certificate chain ($($Chain.Status -join ', '))" }
    # Such a certificate is valid on a PC that was told to trust it, and nowhere else.
    if ($Chain.Thumbprints.Count -lt 2) { return 'is self-signed' }
}

function Test-SignedFolder
{
    # Returns file, sha256 and publisher of every program in the folder. Throws if one does not pass.
    param([string]$Folder, [string]$Thumbprint)

    # The types of scripts\Test-ReleaseSignatures.ps1. An unsigned library beside a program fails too.
    $types = '.exe', '.dll', '.sys', '.msi', '.ps1'
    $root = (Get-Item -LiteralPath $Folder -Force).FullName.TrimEnd('\')
    $files = @(Get-ChildItem -LiteralPath $root -Recurse -File -Force | Where-Object { $types -contains $_.Extension })
    if ($files.Count -eq 0) { throw "There is no program in $root." }

    foreach ($file in $files)
    {
        $name = $file.FullName.Substring($root.Length + 1)
        # Nobody can write to the file while this is open, so the hash belongs to what was checked.
        $stream = [System.IO.File]::OpenRead($file.FullName)
        $algorithm = [System.Security.Cryptography.SHA256]::Create()
        try
        {
            $hash = [BitConverter]::ToString($algorithm.ComputeHash($stream)).Replace('-', '').ToLowerInvariant()
            $signature = Read-Signature $file.FullName
            $problem = Get-SignatureProblem $signature $Thumbprint
            if (-not $problem) { $problem = Get-ChainProblem (Read-CertificateChain $signature.Certificate) }
            if ($problem) { throw "$name $problem." }
        }
        finally
        {
            $algorithm.Dispose()
            $stream.Dispose()
        }
        [pscustomobject]@{ file = $name; sha256 = $hash; publisher = $Thumbprint }
    }
}

# Dot-sourcing only defines the functions.
if ($MyInvocation.InvocationName -ne '.')
{
    try
    {
        # Collected first: if a later program fails, no earlier one is listed as good.
        $records = @(Test-SignedFolder $SignedFolder (ConvertTo-Thumbprint $ExpectedThumbprint))
    }
    catch
    {
        # One line with the reason. The report of PowerShell would be wrapped at the width of a console.
        [Console]::Error.WriteLine($_.Exception.Message)
        exit 1
    }
    foreach ($record in $records) { ConvertTo-Json -Compress -InputObject $record }
}
