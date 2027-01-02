#requires -Version 5.1

<#
.SYNOPSIS
    Tests the signing functions of package.ps1 and verify_signing.ps1 without a certificate.

.DESCRIPTION
    Feeds made-up facts and files to the functions. The files are a few header fields without code, and
    their signatures are filler. Nothing is built or signed, and no certificate store, signtool or
    network is used. test_package.py runs this script and covers the check of a finished ZIP.

.PARAMETER WindowsTrust
    Also looks for the signtool of the installed SDK and checks the signature of Microsoft on it. This
    reads the trusted roots of the PC and goes online for revocation. It does not start signtool.
#>
[CmdletBinding()]
param([switch]$WindowsTrust)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$packageScript = Join-Path (Split-Path -Parent $PSScriptRoot) 'package.ps1'

# As in package.ps1: this defines the functions and checks nothing.
. (Join-Path $PSScriptRoot 'verify_signing.ps1')

# package.ps1 would start a build. It is only parsed, and its functions are defined here.
$parseErrors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($packageScript, [ref]$null, [ref]$parseErrors)
if ($parseErrors) { throw "package.ps1 has syntax errors: $($parseErrors -join '; ')" }
$isFunction = { param($node) $node -is [System.Management.Automation.Language.FunctionDefinitionAst] }
$functionTexts = @($ast.FindAll($isFunction, $false) | ForEach-Object { $_.Extent.Text })
. ([scriptblock]::Create($functionTexts -join "`n"))

# Invoke-Tool takes these from the script that it belongs to.
$repositoryRoot = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$utf8 = New-Object System.Text.UTF8Encoding($false)

$pinned = '0123456789ABCDEF0123456789ABCDEF01234567'
$stranger = 'FEDCBA9876543210FEDCBA9876543210FEDCBA98'
$codeSigning = '1.3.6.1.5.5.7.3.3'
$counts = @{ Passed = 0; Failed = 0 }
$scratch = Join-Path ([System.IO.Path]::GetTempPath()) "rustcapx-signing-$([Guid]::NewGuid().ToString('N'))"

# A script block sees the variables of the function that calls it before those of this script. The
# parameters of Test-That and Assert-Throws therefore have names that no test uses.
function Test-That
{
    param([string]$TestTitle, [scriptblock]$TestBody)

    try
    {
        & $TestBody | Out-Null
        $counts.Passed++
        Write-Host "ok      $TestTitle"
    }
    catch
    {
        $counts.Failed++
        Write-Host "FAILED  ${TestTitle}: $($_.Exception.Message)"
    }
}

function Assert-Equal
{
    param([string]$Actual, [string]$Expected)

    if ($Actual -cne $Expected) { throw "expected '$Expected' and got '$Actual'" }
}

function Assert-Problem
{
    # The reason has to be the expected one. Being refused for something else would prove nothing.
    param([string]$Problem, [string]$Pattern)

    if (-not $Problem) { throw 'it was accepted' }
    if ($Problem -notmatch $Pattern) { throw "it was refused for another reason: $Problem" }
}

function Assert-Throws
{
    param([scriptblock]$ThrowingBody, [string]$ThrownPattern)

    $thrown = ''
    try { & $ThrowingBody | Out-Null }
    catch { $thrown = $_.Exception.Message }
    Assert-Problem $thrown $ThrownPattern
}

function New-Facts
{
    # An object with the given properties, some of them replaced.
    param([hashtable]$Usual, [hashtable]$Changes)

    $facts = $Usual.Clone()
    foreach ($key in $Changes.Keys) { $facts[$key] = $Changes[$key] }
    return [pscustomobject]$facts
}

function New-Program
{
    # The header fields that the hash depends on. The size is no multiple of eight, so signing has to
    # fill the file up.
    param([byte]$Content)

    $bytes = [byte[]]::new(1004)
    $bytes[0x3C] = 0x80
    $bytes[700] = $Content
    return , $bytes
}

function Add-StandIn
{
    # What signing changes in a file: checksum, table entry and a table at the end, here with filler.
    param([byte[]]$Bytes)

    $start = $Bytes.Length + (8 - $Bytes.Length % 8) % 8
    $signed = [byte[]]::new($start + 64)
    $Bytes.CopyTo($signed, 0)
    [BitConverter]::GetBytes([uint32]0xBEEF).CopyTo($signed, 0x80 + 24 + 64)
    [BitConverter]::GetBytes([uint32]$start).CopyTo($signed, 0x80 + 24 + 144)
    [BitConverter]::GetBytes([uint32]64).CopyTo($signed, 0x80 + 24 + 148)
    for ($index = $start; $index -lt $signed.Length; $index++) { $signed[$index] = 0x5A }
    return , $signed
}

function New-Folder
{
    $path = Join-Path $scratch ([Guid]::NewGuid().ToString('N'))
    [void][System.IO.Directory]::CreateDirectory($path)
    return $path
}

[void][System.IO.Directory]::CreateDirectory($scratch)
try
{
    # --- The publisher and the certificate -------------------------------------------------------

    Test-That 'a thumbprint is taken in capitals' {
        Assert-Equal (ConvertTo-Thumbprint $pinned.ToLowerInvariant()) $pinned
    }
    $thumbprints = [ordered]@{
        'an empty thumbprint' = ''
        'a thumbprint that is too short' = $pinned.Substring(1)
        'a thumbprint that is too long' = "0$pinned"
        'a thumbprint with other characters' = $pinned.Replace('0', 'O')
        'a thumbprint with spaces' = $pinned.Insert(2, ' ')
        'a thumbprint with the invisible character of the certificate dialog' = "$([char]0x200E)$pinned"
        'a thumbprint with a line break' = "$pinned`n"
    }
    foreach ($name in $thumbprints.Keys)
    {
        Test-That "$name is refused" { Assert-Throws { ConvertTo-Thumbprint $thumbprints[$name] } '40 hexadecimal digits' }
    }

    $usualCertificate = @{
        HasPrivateKey = $true
        NotBefore = [DateTime]'2026-01-01'
        NotAfter = [DateTime]'2027-01-01'
        Extensions = @()
    }
    function New-Usage
    {
        # The certificate extension that lists what a key may be used for.
        param([string[]]$Oids)

        $list = [System.Security.Cryptography.OidCollection]::new()
        foreach ($oid in $Oids) { [void]$list.Add([System.Security.Cryptography.Oid]::new($oid)) }
        return [System.Security.Cryptography.X509Certificates.X509EnhancedKeyUsageExtension]::new($list, $false)
    }
    $forCode = @(New-Usage $codeSigning)
    $today = [DateTime]'2026-06-01'

    Test-That 'a code signing certificate with its key passes' {
        Assert-Equal (Get-CertificateProblem (New-Facts $usualCertificate @{ Extensions = $forCode }) $today) ''
    }
    Test-That 'a certificate without its private key is refused' {
        $certificate = New-Facts $usualCertificate @{ Extensions = $forCode; HasPrivateKey = $false }
        Assert-Problem (Get-CertificateProblem $certificate $today) 'no private key'
    }
    Test-That 'an expired certificate is refused' {
        Assert-Problem (Get-CertificateProblem (New-Facts $usualCertificate @{ Extensions = $forCode }) $today.AddYears(1)) 'only valid from'
    }
    Test-That 'a certificate that is not valid yet is refused' {
        Assert-Problem (Get-CertificateProblem (New-Facts $usualCertificate @{ Extensions = $forCode }) $today.AddYears(-1)) 'only valid from'
    }
    Test-That 'a certificate for a web server is refused' {
        $certificate = New-Facts $usualCertificate @{ Extensions = @(New-Usage '1.3.6.1.5.5.7.3.1', '1.3.6.1.5.5.7.3.2') }
        Assert-Problem (Get-CertificateProblem $certificate $today) 'not a code signing certificate'
    }
    Test-That 'a certificate that does not list its uses is refused' {
        Assert-Problem (Get-CertificateProblem (New-Facts $usualCertificate @{}) $today) 'not a code signing certificate'
    }

    # --- What Windows reports --------------------------------------------------------------------

    $usualSignature = @{
        Status = 'Valid'
        Type = 'Authenticode'
        Certificate = [pscustomobject]@{ Thumbprint = $pinned; Subject = 'CN=Example Publisher' }
        IsTimestamped = $true
    }
    Test-That 'a valid signature of the publisher with a timestamp passes' {
        Assert-Equal (Get-SignatureProblem (New-Facts $usualSignature @{}) $pinned) ''
    }
    Test-That 'a valid signature of somebody else is refused' {
        Assert-Problem (Get-SignatureProblem (New-Facts $usualSignature @{}) $stranger) 'is signed with the certificate'
    }
    Test-That 'a certificate with the name of the publisher and another key is refused' {
        $certificate = [pscustomobject]@{ Thumbprint = $stranger; Subject = 'CN=Example Publisher' }
        Assert-Problem (Get-SignatureProblem (New-Facts $usualSignature @{ Certificate = $certificate }) $pinned) 'is signed with the certificate'
    }
    Test-That 'an unsigned program is refused' {
        $signature = New-Facts $usualSignature @{ Status = 'NotSigned'; Type = 'None'; Certificate = $null; IsTimestamped = $false }
        Assert-Problem (Get-SignatureProblem $signature $pinned) 'no usable signature \(NotSigned\)'
    }
    Test-That 'a signature in a catalog of this PC is refused' {
        Assert-Problem (Get-SignatureProblem (New-Facts $usualSignature @{ Type = 'Catalog' }) $pinned) 'catalog'
    }
    Test-That 'a signature without a timestamp is refused' {
        Assert-Problem (Get-SignatureProblem (New-Facts $usualSignature @{ IsTimestamped = $false }) $pinned) 'no timestamp'
    }
    foreach ($status in 'HashMismatch', 'NotTrusted', 'UnknownError', 'NotSigned', 'NotSupportedFileFormat', 'Incompatible', '')
    {
        Test-That "a signature of the publisher with the status '$status' is refused" {
            Assert-Problem (Get-SignatureProblem (New-Facts $usualSignature @{ Status = $status }) $pinned) 'Windows refuses'
        }
    }

    $microsoftRoot = '3B1EFD3A66EA28B16697394703A72CA340A05BD5'
    $usualChain = @{ IsValid = $true; Status = @(); Thumbprints = @($pinned, $stranger, $microsoftRoot) }
    Test-That 'a valid certificate chain passes' {
        Assert-Equal (Get-ChainProblem (New-Facts $usualChain @{})) ''
    }
    foreach ($status in 'Revoked', 'RevocationStatusUnknown', 'OfflineRevocation', 'UntrustedRoot', 'PartialChain', 'NotValidForUsage')
    {
        Test-That "a certificate chain with the status $status is refused" {
            Assert-Problem (Get-ChainProblem (New-Facts $usualChain @{ IsValid = $false; Status = @($status) })) $status
        }
    }
    Test-That 'a self-signed certificate is refused where Windows trusts it' {
        Assert-Problem (Get-ChainProblem (New-Facts $usualChain @{ Thumbprints = @($pinned) })) 'self-signed'
    }

    # --- signtool --------------------------------------------------------------------------------

    $microsoft = [pscustomobject]@{ Thumbprint = $stranger; Subject = 'CN=Microsoft Corporation, O=Microsoft Corporation, C=US' }
    $usualTool = @{ Status = 'Valid'; Type = 'Authenticode'; Certificate = $microsoft; IsTimestamped = $true }
    Test-That 'a tool signed by Microsoft passes' {
        Assert-Equal (Get-ToolProblem (New-Facts $usualTool @{}) (New-Facts $usualChain @{})) ''
    }
    Test-That 'an unsigned tool is refused' {
        $signature = New-Facts $usualTool @{ Status = 'NotSigned'; Certificate = $null }
        Assert-Problem (Get-ToolProblem $signature $null) 'no valid signature'
    }
    Test-That 'a tool of another publisher is refused' {
        $other = [pscustomobject]@{ Thumbprint = $stranger; Subject = 'CN=Microsoft Corporation, O=Example, C=US' }
        Assert-Problem (Get-ToolProblem (New-Facts $usualTool @{ Certificate = $other }) (New-Facts $usualChain @{})) 'not by Microsoft'
    }
    Test-That 'a tool below another root is refused, whatever name it carries' {
        # The root of the certificates that Microsoft issues to its customers.
        $chain = New-Facts $usualChain @{ Thumbprints = @($pinned, 'F40042E2E5F7E8EF8189FED15519AECE42C3BFA2') }
        Assert-Problem (Get-ToolProblem (New-Facts $usualTool @{}) $chain) 'root certificate of Microsoft'
    }
    Test-That 'a tool with a revoked certificate is refused' {
        $chain = New-Facts $usualChain @{ IsValid = $false; Status = @('Revoked') }
        Assert-Problem (Get-ToolProblem (New-Facts $usualTool @{}) $chain) 'Revoked'
    }
    Test-That 'the newest installed SDK is used' {
        $kits = New-Folder
        foreach ($folder in '10.0.9.0\x64', '10.0.18362.0\x64', '10.0.26100.0\x64', '10.0.30000.0\x86', 'x64', 'latest\x64')
        {
            [void][System.IO.Directory]::CreateDirectory((Join-Path $kits "bin\$folder"))
            Write-NewFile (Join-Path $kits "bin\$folder\signtool.exe") $utf8.GetBytes('text')
        }
        if ((Find-SignTool $kits) -notlike '*\bin\10.0.26100.0\x64\signtool.exe') { throw "it chose $(Find-SignTool $kits)" }
    }
    Test-That 'without an SDK there is no signtool' {
        Assert-Equal (Find-SignTool (New-Folder)) ''
    }
    Test-That 'a warning of a tool is a failure' {
        Assert-Throws { Invoke-Tool $env:ComSpec @('/d', '/c', 'exit', '2') $scratch } 'failed with exit code 2'
    }
    if ($WindowsTrust)
    {
        Test-That 'Windows confirms the signtool of the installed SDK' {
            if ((Get-SignTool) -notlike '*\x64\signtool.exe') { throw 'it returned another file' }
        }
    }

    # --- Options of package.ps1 ------------------------------------------------------------------

    Test-That 'same-version registry and Git notices have distinct labels' {
        $crate = @{ name = 'async-task'; version = '4.8.0'; source = 'registry+https://github.com/rust-lang/crates.io-index' }
        Assert-Equal (Get-NoticeLabel $crate) 'async-task 4.8.0'
        $crate.source = 'git+https://example.org/task?rev=abc#' + ('a' * 40)
        Assert-Equal (Get-NoticeLabel $crate) "async-task 4.8.0 ($($crate.source))"
        $crate.source = 'git+https://example.org/task?rev=abc'
        Assert-Throws { Get-NoticeLabel $crate } 'Unexpected dependency source'
    }

    foreach ($address in '', 'timestamp.example', 'ftp://timestamp.example', 'C:\server', '\\server\share', 'http://user:secret@timestamp.example')
    {
        Test-That "the timestamp server '$address' is refused" {
            Assert-Throws { ConvertTo-TimestampServer $address } 'TimestampUrl has to be'
        }
    }
    Test-That 'the address of the timestamp server is one word on the command line' {
        Assert-Equal (ConvertTo-TimestampServer 'http://timestamp.example/a b?c="d') 'http://timestamp.example/a%20b?c=%22d'
    }

    # package.ps1 itself, with options it has to refuse before it does anything else. Without PATH it
    # would not find cargo, so a mistake in it cannot start a build here.
    $server = 'http://timestamp.example'
    $options = [ordered]@{
        'build only with a signing request' = @{ BuildOnly = $true; PublisherThumbprint = $pinned; TimestampUrl = $server }, 'BuildOnly cannot sign'
        'build only with a missing timestamp' = @{ BuildOnly = $true; TimestampUrl = '' }, 'BuildOnly cannot sign'
        'build only with a staging folder' = @{ BuildOnly = $true; OutputRoot = 'target' }, 'BuildOnly cannot sign'
        'an empty publisher' = @{ PublisherThumbprint = ''; TimestampUrl = $server }, '40 hexadecimal digits'
        'an unusable publisher' = @{ PublisherThumbprint = 'RustCapX'; TimestampUrl = $server }, '40 hexadecimal digits'
        'a timestamp server without a publisher' = @{ TimestampUrl = $server; Offline = $true }, '40 hexadecimal digits'
        'a publisher without a timestamp server' = @{ PublisherThumbprint = $pinned }, 'TimestampUrl has to be'
        'an empty timestamp server' = @{ PublisherThumbprint = $pinned; TimestampUrl = '' }, 'TimestampUrl has to be'
    }
    foreach ($name in $options.Keys)
    {
        Test-That "package.ps1 stops at $name" {
            $given, $reason = $options[$name]
            $path = $env:PATH
            $env:PATH = ''
            try { Assert-Throws { & $packageScript @given } $reason }
            finally { $env:PATH = $path }
        }
    }

    # --- Hash of a program -----------------------------------------------------------------------

    $program = New-Program 1
    Test-That 'signing does not change the hash of a program' {
        Assert-Equal (Get-ImageHash (Add-StandIn $program) 'x') (Get-ImageHash $program 'x')
    }
    Test-That 'other content changes the hash of a program' {
        if ((Get-ImageHash (New-Program 2) 'x') -ceq (Get-ImageHash $program 'x')) { throw 'the hash is the same' }
    }
    Test-That 'the hash is SHA-256 of the file without checksum, table entry and table' {
        $kept = [System.Collections.Generic.List[byte]]::new($program)
        $kept.RemoveRange(0x80 + 24 + 144, 8)
        $kept.RemoveRange(0x80 + 24 + 64, 4)
        $kept.AddRange([byte[]]::new(4)) # 1004 bytes are filled up to 1008.
        Assert-Equal (Get-ImageHash $program 'x') (Get-Sha256 ([System.IO.MemoryStream]::new($kept.ToArray())))
    }
    Test-That 'data behind the certificate table is refused' {
        $longer = [byte[]]::new(1200)
        (Add-StandIn $program).CopyTo($longer, 0)
        Assert-Throws { Get-ImageHash $longer 'x' } 'does not end the file'
    }

    # --- Folder of programs ----------------------------------------------------------------------

    # From here on made-up answers replace those of Windows. $answers names the signer of each file.
    $answers = @{}
    function Read-Signature
    {
        param([string]$Path)

        $signer = $answers[(Split-Path -Leaf $Path)]
        $certificate = if ($signer) { [pscustomobject]@{ Thumbprint = $signer; Subject = 'CN=Example' } }
        $status = if ($signer) { 'Valid' } else { 'NotSigned' }
        return New-Facts $usualSignature @{ Certificate = $certificate; Status = $status }
    }
    function Read-CertificateChain { param($Certificate) return New-Facts $usualChain @{} }

    $release = New-Folder
    foreach ($name in 'rustcapx-cli.exe', 'rustcapx.exe', 'README.md') { Write-NewFile (Join-Path $release $name) $utf8.GetBytes($name) }
    Test-That 'every program of a folder is listed with its hash' {
        $answers['rustcapx-cli.exe'] = $answers['rustcapx.exe'] = $pinned
        $records = @(Test-SignedFolder $release $pinned)
        # Where Sort-Object puts the hyphen depends on the version of PowerShell.
        $listed = ConvertTo-OrdinalOrder @($records | ForEach-Object { $_.file })
        Assert-Equal ($listed -join ' ') 'rustcapx-cli.exe rustcapx.exe'
        $record = @($records | Where-Object { $_.file -eq 'rustcapx-cli.exe' })[0]
        Assert-Equal $record.sha256 (Get-Sha256 ([System.IO.MemoryStream]::new($utf8.GetBytes('rustcapx-cli.exe'))))
        Assert-Equal $record.publisher $pinned
    }
    Test-That 'one program of somebody else fails the folder' {
        $answers['rustcapx-cli.exe'] = $stranger
        Assert-Throws { Test-SignedFolder $release $pinned } '^rustcapx-cli\.exe is signed with the certificate'
    }
    Test-That 'an unsigned library in a subfolder fails the folder' {
        $answers['rustcapx-cli.exe'] = $answers['rustcapx.exe'] = $pinned
        [void][System.IO.Directory]::CreateDirectory((Join-Path $release 'sub'))
        Write-NewFile (Join-Path $release 'sub\version.dll') $utf8.GetBytes('text')
        Assert-Throws { Test-SignedFolder $release $pinned } '^sub\\version\.dll carries no usable signature'
    }
    Test-That 'a folder without programs fails' {
        Assert-Throws { Test-SignedFolder (New-Folder) $pinned } 'no program'
    }

    # --- Signing step ----------------------------------------------------------------------------

    # Stand-ins for signtool and for the check of its work. $fake says what goes wrong. The names have
    # to differ from those in Add-Signature, whose variables these functions would see first.
    $fake = @{}
    function Invoke-Tool
    {
        param([string]$Path, [string[]]$Arguments, [string]$WorkingDirectory)

        $fake.Commands += "$Path $($Arguments -join ' ')"
        if ($Arguments[0] -eq $fake.FailsAt) { throw "signtool.exe $($Arguments[0]) failed with exit code 2." }
        if ($Arguments[0] -ne 'sign' -or $fake.SignsNothing) { return }
        foreach ($file in @($Arguments -like '*.exe'))
        {
            $target = Join-Path $WorkingDirectory $file
            $content = Add-StandIn ([System.IO.File]::ReadAllBytes($target))
            if ($fake.ChangesCode) { $content[700] = 99 }
            [System.IO.File]::WriteAllBytes($target, $content)
        }
    }
    function Test-SignedFolder
    {
        param([string]$Folder, [string]$Thumbprint)

        if ($fake.WrongPublisher) { throw 'rustcapx.exe is signed with another certificate.' }
        foreach ($file in @(Get-ChildItem -LiteralPath $Folder -File | Where-Object { $_.Name -ne $fake.Skips }))
        {
            $digest = Get-Sha256 ([System.IO.MemoryStream]::new([System.IO.File]::ReadAllBytes($file.FullName)))
            if ($fake.ChecksOtherBytes) { $digest = '0' * 64 }
            [pscustomobject]@{ file = $file.Name; sha256 = $digest; publisher = $Thumbprint }
        }
    }
    function Invoke-SigningStep
    {
        # Runs Add-Signature on two programs while signtool or the check misbehaves as given.
        param([hashtable]$Changes)

        $usual = @{
            Commands = @()
            FailsAt = ''
            SignsNothing = $false
            ChangesCode = $false
            WrongPublisher = $false
            Skips = ''
            ChecksOtherBytes = $false
        }
        foreach ($key in $usual.Keys) { $fake[$key] = $usual[$key] }
        foreach ($key in $Changes.Keys) { $fake[$key] = $Changes[$key] }
        return Add-Signature $originals (New-Folder) 'signtool.exe' $pinned $server
    }
    $originals = @{ 'rustcapx.exe' = New-Program 1; 'rustcapx-mcp.exe' = New-Program 2 }

    Test-That 'signing returns the signed bytes and leaves the originals alone' {
        $signed = Invoke-SigningStep @{}
        Assert-Equal (($signed.Keys | Sort-Object) -join ' ') (($originals.Keys | Sort-Object) -join ' ')
        foreach ($file in $originals.Keys)
        {
            if ($signed[$file].Length -le 1008 -or $originals[$file].Length -ne 1004) { throw "$file has the wrong bytes" }
        }
    }
    Test-That 'signtool gets the pinned certificate of the user, SHA-256 and an RFC 3161 timestamp' {
        [void](Invoke-SigningStep @{})
        Assert-Equal $fake.Commands[0] "signtool.exe sign /fd sha256 /sha1 $pinned /s My /tr $server /td sha256 rustcapx-mcp.exe rustcapx.exe"
        Assert-Equal $fake.Commands[1] "signtool.exe verify /pa /all /tw /sha1 $pinned rustcapx-mcp.exe rustcapx.exe"
        Assert-Equal $fake.Commands.Count 2
    }
    $failures = [ordered]@{
        'signtool gets no timestamp' = @{ FailsAt = 'sign' }, 'sign failed with exit code 2'
        'signtool does not accept the signature' = @{ FailsAt = 'verify' }, 'verify failed with exit code 2'
        'signtool signs nothing' = @{ SignsNothing = $true }, 'did not sign'
        'signtool changes the code' = @{ ChangesCode = $true }, 'changed more'
        'the publisher is the wrong one' = @{ WrongPublisher = $true }, 'another certificate'
        'a program was not checked' = @{ Skips = 'rustcapx.exe' }, 'rustcapx\.exe were not checked'
        'other bytes were checked' = @{ ChecksOtherBytes = $true }, 'were not checked'
    }
    foreach ($name in $failures.Keys)
    {
        Test-That "there is no signed program if $name" {
            $changes, $reason = $failures[$name]
            Assert-Throws { Invoke-SigningStep $changes } $reason
        }
    }
}
finally
{
    # A file that a virus scanner still holds is no failed test.
    Remove-Item -LiteralPath $scratch -Recurse -Force -ErrorAction SilentlyContinue
}

Write-Host "$($counts.Passed) passed, $($counts.Failed) failed"
if ($counts.Failed -gt 0) { exit 1 }
