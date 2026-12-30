#requires -Version 5.1

# Synthetic metadata only. No store, registry, SDK files, keys or network.
using namespace System.Security.Cryptography
using namespace System.Security.Cryptography.X509Certificates

. (Join-Path $PSScriptRoot 'signing_readiness.ps1')

function New-Usage
{
    param([string]$Oid)

    $uses = [OidCollection]::new()
    [void]$uses.Add([Oid]::new($Oid))
    return [X509EnhancedKeyUsageExtension]::new($uses, $false)
}

$code = New-Usage '1.3.6.1.5.5.7.3.3'
$today = [DateTime]::Now
$valid = @{
    Subject = 'CN=Hidden Publisher'; Issuer = 'CN=Hidden Issuer'; Thumbprint = 'A' * 40
    NotBefore = $today.AddDays(-1); NotAfter = $today.AddDays(1); HasPrivateKey = $true
    Extensions = @($code, [X509KeyUsageExtension]::new('DigitalSignature', $true))
}
$other = 'B' * 40
$inputs = @([pscustomobject]$valid)
$failRead = $false
function Read-PersonalCertificates
{
    if ($failRead) { throw 'Hidden store error' }
    $inputs
}

# Simulate a newer x86-only tool, misleading directory names and two x64 versions.
$kits = Join-Path "$env:SystemDrive\" 'FakeSDK'
$files = @('10.0.30000.0\x86\signtool.exe', '10.0.9.0\x64\signtool.exe', 'latest\x64\signtool.exe')
foreach ($name in 'signtool.exe', 'mssign32.dll', 'wintrust.dll') { $files += "10.0.26100.0\x64\$name" }
function Read-SdkSigningTools { Find-SdkSigningTools $kits }
function Get-ChildItem
{
    param([string]$LiteralPath, [switch]$Directory)

    foreach ($name in '10.0.9.0', '10.0.30000.0', 'latest', '10.0.26100.0')
    {
        [pscustomobject]@{ Name = $name; FullName = Join-Path $LiteralPath $name }
    }
}
function Test-SdkItem
{
    param([string]$Path, [switch]$File)

    if (-not $File) { return $true }
    return $files -contains $Path.Substring("$kits\bin\".Length)
}

function Assert-Report
{
    param([bool]$Found, [string]$Expected, [switch]$Show)

    $report = Get-SigningReadiness -ShowThumbprints:$Show
    $text = $report.Lines -join ' '
    if ($text -match 'Hidden' -or $text.Contains($other) -or $text.Contains($valid.Thumbprint) -ne $Show.IsPresent)
    {
        throw "Wrong identity disclosure for '$Expected'"
    }
    if ($report.Found -ne $Found -or $text -notlike "*$Expected*") { throw "Expected '$Expected' and Found=$Found, got $text" }
    Write-Host "ok      $Expected"
}

Assert-Report $true '10.0.26100.0 x64 signtool.exe'
if ((Get-PublisherProblems $inputs[0] $valid.NotBefore) -or (Get-PublisherProblems $inputs[0] $valid.NotAfter))
{
    throw 'The validity interval must include both endpoints.'
}
$cases = [ordered]@{
    'no private key' = @{ HasPrivateKey = $false }
    'expired' = @{ NotAfter = $today.AddHours(-1) }
    'not yet valid' = @{ NotBefore = $today.AddHours(1) }
    'self-signed' = @{ Issuer = $valid.Subject }
    'missing explicit code signing usage' = @{ Extensions = @() }
    'missing explicit code signing usage (1)' = @{ Extensions = @(New-Usage '1.3.6.1.5.5.7.3.1') }
    'key usage excludes' = @{ Extensions = @($code, [X509KeyUsageExtension]::new('KeyEncipherment', $true)) }
    'certificate authority' = @{ Extensions = @($code, [X509BasicConstraintsExtension]::new($true, $false, 0, $true)) }
}
foreach ($reason in $cases.Keys)
{
    $bad = $valid.Clone()
    $bad.Thumbprint = $other
    foreach ($key in $cases[$reason].Keys) { $bad[$key] = $cases[$reason][$key] }
    $inputs = @([pscustomobject]$bad)
    Assert-Report $false $reason
}
$inputs += [pscustomobject]$valid
Assert-Report $true 'Certificates checked = 2   Candidates = 1'
Assert-Report $true 'Candidate thumbprint' -Show
$inputs = @()
Assert-Report $false 'Certificates checked = 0   Candidates = 0*Obtain or renew'
$failRead = $true
Assert-Report $false 'Cannot read CurrentUser\My'
$failRead = $false
$inputs = @([pscustomobject]$valid)
$files = @($files -notlike '*wintrust.dll')
Assert-Report $false '10.0.26100.0 x64 lacks wintrust.dll'
$files = @($files -notlike '*\x64\*')
Assert-Report $false 'No installed x64 SDK signtool.exe found.*Install or repair'
$kits = ''
Assert-Report $false 'No installed x64 SDK'
$kits = '\\Hidden\Share'
Assert-Report $false 'Cannot inspect the SDK'
