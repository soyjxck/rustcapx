#requires -Version 5.1

<#
.SYNOPSIS
    Builds RustCapX and packs a portable ZIP, unsigned unless you name your certificate.

.DESCRIPTION
    Compiles rustcapx.exe, rustcapx-cli.exe and rustcapx-mcp.exe with one compiler job, checks the three
    files and packs them with the licenses, Cargo.lock and a dependency inventory. Every run writes to a
    new folder below target\portable. The script overwrites and deletes nothing, never starts the
    programs it builds, and does not install or publish anything.

    Without a certificate the ZIP is an unsigned preview for local use. With -PublisherThumbprint and
    -TimestampUrl the script signs copies of the checked programs and packs them only if their
    signature, timestamp and certificate chain are valid. If signing fails there is no ZIP. The script
    never packs an unsigned one instead.

    rust\PACKAGING.md describes the contents, the checks, signing and what is open before the ZIP may
    be given to others.

.PARAMETER OutputRoot
    Folder in which the run creates its own folder. Default: target\portable in the repository.

.PARAMETER Offline
    Keeps cargo off the network. Every locked crate has to be in the local cargo cache already.
    Signing goes online all the same, for the timestamp and to ask whether a certificate was revoked.

.PARAMETER LlvmMingw
    Build x64 Windows programs with the reviewed LLVM-MinGW toolchain and the Windows UCRT.

.PARAMETER TargetSysroot
    Optional sysroot for the x86_64-pc-windows-gnullvm target standard library.

.PARAMETER PublisherThumbprint
    SHA-1 thumbprint of the code signing certificate, 40 hexadecimal digits. The certificate has to be
    in the personal store of the current user (CurrentUser\My), with its private key there or on a
    token. The script takes no key file and no password.

.PARAMETER TimestampUrl
    Address of an RFC 3161 time stamping server, usually that of your certificate authority. Signing
    always needs one.

.OUTPUTS
    The full path of the finished ZIP.

.EXAMPLE
    powershell -NoProfile -ExecutionPolicy Bypass -File rust\package.ps1 -Offline

.EXAMPLE
    powershell -NoProfile -ExecutionPolicy Bypass -File rust\package.ps1 -PublisherThumbprint $thumbprint -TimestampUrl $server
#>
[CmdletBinding()]
param(
    [string]$OutputRoot,
    [switch]$Offline,
    [string]$PublisherThumbprint,
    [string]$TimestampUrl,
    [switch]$LlvmMingw,
    [string]$TargetSysroot
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if ($TargetSysroot -and -not $LlvmMingw) { throw 'TargetSysroot needs -LlvmMingw.' }
$rustTarget = if ($LlvmMingw) { 'x86_64-pc-windows-gnullvm' } else { 'x86_64-pc-windows-msvc' }
$cratesIo = 'registry+https://github.com/rust-lang/crates.io-index'

# The programs of the package with their PE subsystem: 2 opens windows, 3 uses a console.
$programs = [ordered]@{ 'rustcapx.exe' = 2; 'rustcapx-cli.exe' = 3; 'rustcapx-mcp.exe' = 3 }

# The parts of Windows the programs may import, beside the API sets (api-ms-win-*). Any other DLL is
# something the package does not contain: the VC++ runtime, an overlay, RTSS, NVML, .NET.
$windowsLibraries = @(
    'advapi32', 'bcrypt', 'bcryptprimitives', 'combase', 'comctl32', 'comdlg32', 'dwmapi', 'gdi32',
    'imm32', 'kernel32', 'ntdll', 'ole32', 'oleaut32', 'opengl32', 'pdh', 'rpcrt4', 'shcore', 'shell32',
    'shlwapi', 'tdh', 'user32', 'userenv', 'uxtheme', 'version', 'winmm', 'ws2_32')

$repositoryRoot = Split-Path -Parent $PSScriptRoot
$targetRoot = Join-Path $repositoryRoot 'target'
$ignoreCase = [StringComparison]::OrdinalIgnoreCase
$utf8 = New-Object System.Text.UTF8Encoding($false)
$latin1 = [System.Text.Encoding]::GetEncoding(28591)

function Invoke-Tool
{
    # Runs a tool and returns its standard output. Progress and errors go to the console. Every exit code
    # but 0 is a failure. The arguments are words without spaces; paths go through the environment or
    # the working directory.
    param([string]$Path, [string[]]$Arguments, [string]$WorkingDirectory = $repositoryRoot)

    $start = New-Object System.Diagnostics.ProcessStartInfo
    $start.FileName = $Path
    $start.Arguments = $Arguments -join ' '
    $start.WorkingDirectory = $WorkingDirectory
    $start.UseShellExecute = $false
    $start.RedirectStandardOutput = $true
    $start.StandardOutputEncoding = $utf8
    $process = [System.Diagnostics.Process]::Start($start)
    try
    {
        $output = $process.StandardOutput.ReadToEnd()
        $process.WaitForExit()
        if ($process.ExitCode -ne 0)
        {
            throw "$(Split-Path -Leaf $Path) $($Arguments[0]) failed with exit code $($process.ExitCode)."
        }
        return $output
    }
    finally
    {
        $process.Dispose()
    }
}

function ConvertTo-OrdinalOrder
{
    # Sort-Object follows the culture of the PC. The order in the package must not.
    param([string[]]$Items)

    [Array]::Sort($Items, [StringComparer]::Ordinal)
    return $Items
}

function Get-Sha256
{
    param([System.IO.Stream]$Stream)

    $algorithm = [System.Security.Cryptography.SHA256]::Create()
    try
    {
        return [BitConverter]::ToString($algorithm.ComputeHash($Stream)).Replace('-', '').ToLowerInvariant()
    }
    finally
    {
        $algorithm.Dispose()
    }
}

function Get-SourceFingerprint
{
    # One hash over the paths and contents of the files the build reads from the repository. That is
    # every file in rust\, hidden ones too, as in source_fingerprint of verify_package.py.
    $paths = @('Cargo.toml', 'Cargo.lock', 'rust-toolchain.toml', '.cargo\config.toml' |
        ForEach-Object { Join-Path $repositoryRoot $_ } |
        Where-Object { Test-Path -LiteralPath $_ -PathType Leaf })
    $paths += @(Get-ChildItem -LiteralPath $PSScriptRoot -Recurse -File -Force | ForEach-Object { $_.FullName })

    $lines = foreach ($path in (ConvertTo-OrdinalOrder $paths))
    {
        $stream = [System.IO.File]::OpenRead($path)
        try { "$(Get-Sha256 $stream)  $($path.Substring($repositoryRoot.Length).TrimStart('\'))" }
        finally { $stream.Dispose() }
    }
    return Get-Sha256 ([System.IO.MemoryStream]::new($utf8.GetBytes($lines -join "`n")))
}

function Get-ForeignInputs
{
    # The repository files outside rust\ that a program was compiled from. cargo lists the inputs of
    # its own packages beside the program, files embedded with include_bytes! and the like included:
    # "program: input input ...", with a backslash before every space inside a path.
    param([string]$Program)

    $line = [System.IO.File]::ReadAllLines([System.IO.Path]::ChangeExtension($Program, '.d'))[0]
    foreach ($entry in ($line -split '(?<!\\) ' | Select-Object -Skip 1))
    {
        $path = [System.IO.Path]::GetFullPath($entry.Replace('\ ', ' '))
        $isExpected = $path.StartsWith("$PSScriptRoot\", $ignoreCase) -or $path.StartsWith("$targetRoot\", $ignoreCase)
        if (-not $isExpected) { $path }
    }
}

function Read-ProgramHeader
{
    # Reads the PE header of an x64 program and refuses every other file. The offsets are those of
    # the PE format specification for PE32+.
    param([byte[]]$Bytes, [string]$Name)

    $pe = [BitConverter]::ToInt32($Bytes, 0x3C)
    $optional = $pe + 24
    if ([BitConverter]::ToUInt32($Bytes, $pe) -ne 0x4550 -or
        [BitConverter]::ToUInt16($Bytes, $pe + 4) -ne 0x8664 -or
        [BitConverter]::ToUInt16($Bytes, $optional) -ne 0x20B)
    {
        throw "$Name is not an x64 program."
    }

    $sectionCount = [BitConverter]::ToUInt16($Bytes, $pe + 6)
    $sectionTable = $optional + [BitConverter]::ToUInt16($Bytes, $pe + 20)

    function ConvertTo-FileOffset
    {
        param([long]$Address)

        for ($index = 0; $index -lt $sectionCount; $index++)
        {
            $section = $sectionTable + 40 * $index
            $start = [long][BitConverter]::ToUInt32($Bytes, $section + 12)
            $size = [long][BitConverter]::ToUInt32($Bytes, $section + 16)
            if ($Address -ge $start -and $Address -lt $start + $size)
            {
                return [int]($Address - $start + [BitConverter]::ToUInt32($Bytes, $section + 20))
            }
        }
        throw "$Name has an address outside its sections."
    }

    $imports = @()
    $descriptor = ConvertTo-FileOffset ([BitConverter]::ToUInt32($Bytes, $optional + 120))
    while (($nameAddress = [BitConverter]::ToUInt32($Bytes, $descriptor + 12)) -ne 0)
    {
        $first = ConvertTo-FileOffset $nameAddress
        $end = [Array]::IndexOf($Bytes, [byte]0, $first)
        $imports += [System.Text.Encoding]::ASCII.GetString($Bytes, $first, $end - $first)
        $descriptor += 20
    }

    return [pscustomobject]@{
        Linker = "$($Bytes[$optional + 2]).$($Bytes[$optional + 3])"
        Subsystem = [int][BitConverter]::ToUInt16($Bytes, $optional + 68)
        DelayImports = [BitConverter]::ToUInt64($Bytes, $optional + 216) -ne 0
        IsManaged = [BitConverter]::ToUInt32($Bytes, $optional + 224) -ne 0
        IsSigned = [BitConverter]::ToUInt64($Bytes, $optional + 144) -ne 0
        Imports = @(ConvertTo-OrdinalOrder $imports)
    }
}

function Get-LicenseFiles
{
    # Relative paths of the license and notice files of a crate, with the texts beside bundled fonts.
    param([string]$Directory)

    foreach ($file in [System.IO.Directory]::GetFiles($Directory, '*', 'AllDirectories'))
    {
        $relative = $file.Substring($Directory.Length + 1)
        if ($relative -match '^(tests|examples|benches)\\' -or $relative -match '\.rs$') { continue }
        if ($relative -match '(^|\\)(licen[cs]e|copying|copyright|notice|unlicense)[^\\]*$' -or
            $relative -match '^fonts\\.+\.txt$')
        {
            $relative
        }
    }
}

function Get-EguiFontCredits
{
    # Keep the credits tied to the actual TrueType files in the locked crate.
    # name table IDs 0 and 7 supply the copyright and trademark lines missing
    # from the generic OFL and UFL texts. Keep the original license bodies intact.
    param([string]$Directory, [string]$Desktop)

    $fonts = @{
        'Hack-Regular.ttf' = '15f55cc0c85a2988d2b4b3a8cdb5d77fdfbaf319e1bb5309d725db9818fb7125'
        'NotoEmoji-Regular.ttf' = '415dc6290378574135b64c808dc640c1df7531973290c4970c51fdeb849cb0c5'
        'Ubuntu-Light.ttf' = '80307b8da7649aa4ee4d484b232140e3ce1ec0ca093073d3c53c8f5a5ced7a70'
        'emoji-icon-font.ttf' = '3a706840d2f888b83c184f7d41900dbaa0151a806c4d130cc88539d53fedef0a'
    }
    foreach ($name in $fonts.Keys)
    {
        $bytes = [System.IO.File]::ReadAllBytes((Join-Path $Directory "fonts\$name"))
        if ((Get-Sha256 ([System.IO.MemoryStream]::new($bytes))) -cne $fonts[$name] -or
            -not $Desktop.Contains($latin1.GetString($bytes)))
        {
            throw "Check the embedded font and its attribution: $name"
        }
    }
    return @{
        'fonts\OFL.txt' = @(
            'Noto Emoji (NotoEmoji-Regular.ttf, Version 1.05 uh)'
            'Copyright 2013 Google Inc. All Rights Reserved.'
            'Noto is a trademark of Google Inc.'
        ) -join "`n"
        'fonts\UFL.txt' = @(
            'Ubuntu Light (Ubuntu-Light.ttf, 0.83)'
            'Copyright 2011 Canonical Ltd.  Licensed under the Ubuntu Font Licence 1.0'
            'Ubuntu and Canonical are registered trademarks of Canonical Ltd.'
        ) -join "`n"
    }
}

function Write-NewFile
{
    # Fails if the file exists.
    param([string]$Path, [byte[]]$Content)

    $stream = New-Object System.IO.FileStream($Path, [System.IO.FileMode]::CreateNew, [System.IO.FileAccess]::Write)
    try { $stream.Write($Content, 0, $Content.Length) }
    finally { $stream.Dispose() }
}

function Get-ImageHash
{
    # The Authenticode hash of a program: SHA-256 without the parts that signing changes. Those are the
    # checksum, the header entry of the certificate table and the table, which has to end the file. A
    # signed and an unsigned copy of one build have the same hash. verify_package.py computes it again
    # in split_signature.
    param([byte[]]$Bytes, [string]$Name)

    $optional = [BitConverter]::ToInt32($Bytes, 0x3C) + 24
    $entry = $optional + 144
    $table = [long][BitConverter]::ToUInt32($Bytes, $entry)
    $size = [long][BitConverter]::ToUInt32($Bytes, $entry + 4)
    $end = $Bytes.Length
    if ($table -ne 0 -or $size -ne 0)
    {
        if ($size -eq 0 -or $table + $size -ne $end) { throw "The certificate table of $Name does not end the file." }
        $end = [int]$table
    }

    $algorithm = [System.Security.Cryptography.SHA256]::Create()
    try
    {
        [void]$algorithm.TransformBlock($Bytes, 0, $optional + 64, $null, 0)
        [void]$algorithm.TransformBlock($Bytes, $optional + 68, $entry - $optional - 68, $null, 0)
        [void]$algorithm.TransformBlock($Bytes, $entry + 8, $end - $entry - 8, $null, 0)
        # The table starts at a multiple of eight bytes. The zeros that fill the gap before it count.
        $padding = [byte[]]::new((8 - $end % 8) % 8)
        [void]$algorithm.TransformFinalBlock($padding, 0, $padding.Length)
        return [BitConverter]::ToString($algorithm.Hash).Replace('-', '').ToLowerInvariant()
    }
    finally
    {
        $algorithm.Dispose()
    }
}

# The functions below only run for a signed package. Those of tools\verify_signing.ps1 are loaded then.

function ConvertTo-TimestampServer
{
    # The address as one word for the command line of signtool. Other programs can read command lines, so
    # a user name or password must not be in it.
    param([string]$Text)

    $address = $null
    if (-not [Uri]::TryCreate($Text, [UriKind]::Absolute, [ref]$address) -or
        $address.Scheme -notin 'http', 'https' -or $address.UserInfo)
    {
        throw '-TimestampUrl has to be the http or https address of an RFC 3161 time stamping server, without a user name.'
    }
    return $address.AbsoluteUri
}

function Get-CertificateProblem
{
    # Why a certificate cannot sign a release, or nothing.
    param($Certificate, [DateTime]$Now)

    if (-not $Certificate.HasPrivateKey) { return 'has no private key in this store' }
    if ($Now -lt $Certificate.NotBefore -or $Now -gt $Certificate.NotAfter)
    {
        return "is only valid from $($Certificate.NotBefore.ToString('yyyy-MM-dd')) to " +
            $Certificate.NotAfter.ToString('yyyy-MM-dd')
    }
    # A certificate that does not list its uses is good for all of them. Only one for code counts here.
    $uses = @($Certificate.Extensions |
        Where-Object { $_ -is [System.Security.Cryptography.X509Certificates.X509EnhancedKeyUsageExtension] } |
        ForEach-Object { $_.EnhancedKeyUsages } | ForEach-Object { $_.Value })
    if ($uses -notcontains '1.3.6.1.5.5.7.3.3') { return 'is not a code signing certificate' }
}

function Assert-PublisherCertificate
{
    # Looks for the certificate before the build, only where signtool will look too: in the personal
    # store of the current user. This reads public data. The key stays where it is, and Windows asks for
    # a PIN when signtool uses it.
    param([string]$Thumbprint)

    $store = [System.Security.Cryptography.X509Certificates.X509Store]::new('My',
        [System.Security.Cryptography.X509Certificates.StoreLocation]::CurrentUser)
    $store.Open('ReadOnly, OpenExistingOnly')
    try { $certificates = @($store.Certificates | Where-Object { $_.Thumbprint -eq $Thumbprint }) }
    finally { $store.Close() }

    if ($certificates.Count -ne 1) { throw "There is no certificate $Thumbprint in CurrentUser\My." }
    $problem = Get-CertificateProblem $certificates[0] ([DateTime]::Now)
    if (-not $problem) { $problem = Get-ChainProblem (Read-CertificateChain $certificates[0]) }
    if ($problem) { throw "The certificate $Thumbprint $problem." }
}

function Find-SignTool
{
    # The x64 signtool of the newest SDK version in a folder of the Windows Kits, or nothing.
    param([string]$KitsRoot)

    $versions = Join-Path $KitsRoot 'bin'
    if (-not (Test-Path -LiteralPath $versions -PathType Container)) { return }
    Get-ChildItem -LiteralPath $versions -Directory |
        Where-Object { $_.Name -match '\A10(\.[0-9]{1,9}){3}\z' } |
        Sort-Object { [Version]$_.Name } -Descending |
        ForEach-Object { Join-Path $_.FullName 'x64\signtool.exe' } |
        Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } |
        Select-Object -First 1
}

function Get-ToolProblem
{
    # Why a file does not count as a tool of Microsoft, or nothing. The roots are those of Microsoft's own
    # code (https://www.microsoft.com/pkiops/docs/repository.htm). Its Identity Verification root is not
    # one of them, because the certificates below that one belong to customers.
    param($Signature, $Chain)

    $roots = @(
        '3B1EFD3A66EA28B16697394703A72CA340A05BD5' # Microsoft Root Certificate Authority 2010
        '8F43288AD272F3103B6FB1428485EA3014C0BCFE' # Microsoft Root Certificate Authority 2011
    )
    if ($Signature.Status -ne 'Valid') { return "has no valid signature ($($Signature.Status))" }
    if ($Signature.Certificate.Subject -notmatch '(\A|, )O=Microsoft Corporation(,|\z)')
    {
        return "is signed by '$($Signature.Certificate.Subject)' and not by Microsoft"
    }
    $problem = Get-ChainProblem $Chain
    if ($problem) { return $problem }
    if ($roots -notcontains $Chain.Thumbprints[-1]) { return 'does not lead to a root certificate of Microsoft' }
}

function Get-SignTool
{
    # signtool.exe of the installed Windows SDK, from the registry key that only administrators can change.
    # PATH does not count, and neither does a copy in another folder: signtool takes the two libraries
    # that do the work from the folder it is in. They are checked with it.
    $key = 'HKEY_LOCAL_MACHINE\SOFTWARE\WOW6432Node\Microsoft\Windows Kits\Installed Roots'
    $kitsRoot = [Microsoft.Win32.Registry]::GetValue($key, 'KitsRoot10', $null)
    $signTool = if ($kitsRoot) { Find-SignTool $kitsRoot }
    if (-not $signTool)
    {
        throw 'Signing needs signtool.exe of an installed Windows SDK (Windows SDK Signing Tools for Desktop Apps).'
    }

    foreach ($name in 'signtool.exe', 'mssign32.dll', 'wintrust.dll')
    {
        $path = Join-Path (Split-Path -Parent $signTool) $name
        $signature = Read-Signature $path
        $chain = if ($signature.Certificate) { Read-CertificateChain $signature.Certificate }
        $problem = Get-ToolProblem $signature $chain
        if ($problem) { throw "$path $problem." }
    }
    return $signTool
}

function Add-Signature
{
    # Signs copies of the checked programs in an empty folder and returns the signed bytes by name. The
    # programs that cargo built stay unsigned, so no later unsigned package can contain a signed one.
    param([hashtable]$Checked, [string]$Folder, [string]$SignTool, [string]$Thumbprint, [string]$TimestampServer)

    $names = @(ConvertTo-OrdinalOrder @($Checked.Keys))
    foreach ($name in $names) { Write-NewFile (Join-Path $Folder $name) $Checked[$name] }

    # If signtool gets no timestamp, it signs anyway and only warns, with exit code 2. Invoke-Tool takes
    # that for a failure. /td has to follow /tr, or signtool asks for a SHA-1 timestamp.
    $sign = @('sign', '/fd', 'sha256', '/sha1', $Thumbprint, '/s', 'My', '/tr', $TimestampServer, '/td', 'sha256')
    [void](Invoke-Tool $SignTool ($sign + $names) $Folder)
    # /tw warns without a timestamp, and /sha1 names the only signer allowed ("signtool verify /?").
    $verify = @('verify', '/pa', '/all', '/tw', '/sha1', $Thumbprint)
    [void](Invoke-Tool $SignTool ($verify + $names) $Folder)

    # The check that verify_package.py will repeat for the ZIP. It throws if a program does not pass.
    $records = @(Test-SignedFolder $Folder $Thumbprint)
    $signed = @{}
    foreach ($name in $names)
    {
        $bytes = [System.IO.File]::ReadAllBytes((Join-Path $Folder $name))
        $hash = Get-Sha256 ([System.IO.MemoryStream]::new($bytes))
        $passed = @($records | Where-Object { $_.file -ceq $name -and $_.sha256 -ceq $hash })
        if ($passed.Count -ne 1) { throw "These bytes of $name were not checked." }
        if ($bytes.Length -le $Checked[$name].Length) { throw "signtool did not sign $name." }
        if ((Get-ImageHash $bytes $name) -cne (Get-ImageHash $Checked[$name] $name))
        {
            throw "signtool changed more of $name than its signature."
        }
        $signed[$name] = $bytes
    }
    return $signed
}

# --- Inputs -------------------------------------------------------------------------------------

# Naming one of the two signing options asks for a signed package. An empty value, such as a variable
# that the caller forgot to set, stops the run here and does not lead to an unsigned package.
$isSigned = $PSBoundParameters.ContainsKey('PublisherThumbprint') -or $PSBoundParameters.ContainsKey('TimestampUrl')
$kind = if ($isSigned) { 'signed' } else { 'unsigned' }
$publisher = 'none'
if ($isSigned)
{
    . (Join-Path $PSScriptRoot 'tools\verify_signing.ps1')
    $publisher = ConvertTo-Thumbprint $PublisherThumbprint
    $timestampServer = ConvertTo-TimestampServer $TimestampUrl
    Assert-PublisherCertificate $publisher
    $signTool = Get-SignTool
    Write-Host "The programs will be signed with $publisher by $signTool"
}

$isMissing = { -not (Test-Path -LiteralPath (Join-Path $repositoryRoot $_) -PathType Leaf) }
$missing = @('Cargo.toml', 'Cargo.lock', 'LICENSE', 'rust\Cargo.toml', 'rust\README.md',
    'rust\PACKAGING.md', 'rust\DEVELOPER_KIT.md', 'rust\WINDOWS_VALIDATION.md',
    'rust\notices\capframex-NOTICE.txt', 'rust\notices\presentmon-LICENSE.txt',
    'rust\SOURCE_BUNDLE.md', 'rust\tools\stage_eframe.py', 'rust\notices\manifest.json', 'rust\notices\windows.json' | Where-Object $isMissing)
if ($missing.Count -gt 0) { throw "The package needs these files in the repository: $($missing -join ', ')" }

$outputPath = Join-Path $targetRoot 'portable'
if ($OutputRoot)
{
    $outputPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputRoot)
    $outputPath = [System.IO.Path]::GetFullPath($outputPath).TrimEnd('\')
    if ("$outputPath\".StartsWith("$repositoryRoot\", $ignoreCase) -and
        -not "$outputPath\".StartsWith("$targetRoot\", $ignoreCase))
    {
        throw "Inside the repository, packages belong below ${targetRoot}: $outputPath"
    }
}

$python = (Get-Command python -CommandType Application | Select-Object -First 1).Source
$cargo = (Get-Command cargo -CommandType Application | Select-Object -First 1).Source
$rustc = (Get-Command rustc -CommandType Application | Select-Object -First 1).Source
$git = Get-Command git -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1

# Without Git the package names no commit and its files are dated 1980, the first year a ZIP can store.
$commit = 'unknown'
$timestamp = [DateTimeOffset]::new(1980, 1, 1, 0, 0, 0, [TimeSpan]::Zero)
if ($git -and (Test-Path -LiteralPath (Join-Path $repositoryRoot '.git')))
{
    $commit = (Invoke-Tool $git.Source @('rev-parse', 'HEAD')).Trim()
    $commitTime = (Invoke-Tool $git.Source @('show', '-s', '--format=%ct', 'HEAD')).Trim()
    $timestamp = [DateTimeOffset]::FromUnixTimeSeconds([long]$commitTime)
    $changes = Invoke-Tool $git.Source @('status', '--porcelain', '--', 'Cargo.toml', 'Cargo.lock', 'LICENSE', 'rust')
    if ($changes) { $commit += ' with uncommitted changes' }
}

# --- Build --------------------------------------------------------------------------------------

# Folders whose names must not end up in the programs: they contain the Windows user name. rustc
# applies the last prefix that matches, so the general one comes first.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$localFolders = [ordered]@{ $env:USERPROFILE = 'home'; $cargoHome = 'cargo'; $repositoryRoot = 'rustcapx' }

# Both build options use Windows system DLLs only. For LLVM-MinGW, pin the
# startup and runtime objects together with their notices. The Windows UCRT
# itself stays on the user's system.
if ($LlvmMingw)
{
    $linker = (Get-Command x86_64-w64-mingw32-clang -CommandType Application | Select-Object -First 1).Source
    $mingwRoot = Split-Path -Parent (Split-Path -Parent $linker)
    $runtimePins = @{
        'x86_64-w64-mingw32/lib/crt2.o' = 'FB292E880EC2830B952D03E13907DFACB6A2F0F7D1C2D30D94DF55CCA10F17D0'
        'x86_64-w64-mingw32/lib/crtbegin.o' = 'F72385E206EFC6D777D271AB3EE45C51111C670B157FAA51BD4FF74FBBA6B54F'
        'x86_64-w64-mingw32/lib/crtend.o' = 'A48AE94A2EE490BCE809DA4FA81476B6B6FE75F86923E4E393698545D8D0AC38'
        # The UCRT edition uses identical import archives. Both contain
        # libucrt_extra objects that the linker can absorb into the programs.
        'x86_64-w64-mingw32/lib/libmsvcrt.a' = '8ACA81D9B7F6B04E7B2D005B64E3946B981EF84EE94A55A3946A1D6E88C653A5'
        'x86_64-w64-mingw32/lib/libucrt.a' = '8ACA81D9B7F6B04E7B2D005B64E3946B981EF84EE94A55A3946A1D6E88C653A5'
        'x86_64-w64-mingw32/lib/libmingw32.a' = '9FF04B40AB9481100BB5604A9AFADB596682C53D5B6DA2398FB3098F27FA9B07'
        'x86_64-w64-mingw32/lib/libmingwex.a' = '3C08E41F4085C7C87855B8D667DE715AF70915E7AE54B92653D8359EC43A29D2'
        'x86_64-w64-mingw32/lib/libunwind.a' = '83E5AE7B99DA09A2BC4B869EB1CB13AE908DF5097A76448E7F730C0CBBD8DDA5'
        'lib/clang/23/lib/windows/libclang_rt.builtins-x86_64.a' = '7A59FBF79F7FC8CC30A6B9F21BDA24AB4840CC4ACAD0C7FC7D191A9BF53C95F5'
    }
    foreach ($file in $runtimePins.Keys)
    {
        $hash = (Get-FileHash -LiteralPath (Join-Path $mingwRoot $file) -Algorithm SHA256).Hash
        if ($hash -ne $runtimePins[$file]) { throw "Review the LLVM-MinGW runtime for $file." }
    }
    $localFolders[$mingwRoot] = 'llvm-mingw'
    $rustFlags = @('-Clink-arg=-static', '-Clink-arg=-Wl,--no-insert-timestamp', '-Cstrip=symbols')
    if ($TargetSysroot)
    {
        $sysroot = (Resolve-Path -LiteralPath $TargetSysroot).ProviderPath
        if (-not (Test-Path -LiteralPath (Join-Path $sysroot "lib\rustlib\$rustTarget\lib") -PathType Container))
        {
            throw "Missing $rustTarget standard library in the supplied sysroot."
        }
        $localFolders[$sysroot] = 'rust-std'
        $rustFlags += "--sysroot=$sysroot"
    }
    $targetInfo = "Target: $rustTarget, release profile, Windows UCRT"
}
else
{
    $rustFlags = @('-Ctarget-feature=+crt-static', '-Clink-arg=/Brepro')
    $targetInfo = "Target: $rustTarget, release profile, static C runtime"
}
$rustFlags += @($localFolders.Keys | ForEach-Object { "--remap-path-prefix=$_=$($localFolders[$_])" })

$buildEnvironment = @{
    CARGO_TARGET_DIR = $targetRoot
    CARGO_INCREMENTAL = '0'
    CARGO_ENCODED_RUSTFLAGS = $rustFlags -join [string][char]0x1F
}
if ($LlvmMingw) { $buildEnvironment['CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER'] = $linker }
$lock = @('--locked')
if ($Offline) { $lock += '--offline' }

$metadataArguments = @('metadata', '--format-version=1', "--filter-platform=$rustTarget") + $lock
$buildArguments = @('build', '--release', '--jobs=1', "--target=$rustTarget", '--package=rustcapx',
    '--message-format=json-render-diagnostics') + $lock
$buildArguments += @($programs.Keys | ForEach-Object { "--bin=$($_.Replace('.exe', ''))" })

# Compiler settings of the calling shell must not change the result. They are back afterwards. RUSTC
# stands for RUSTC_WRAPPER and the like as well. It also matches every RUSTCAPX_ variable, which is fine:
# no build step reads one.
$callerEnvironment = @{}
foreach ($name in @([Environment]::GetEnvironmentVariables().Keys))
{
    if ($name -match '^(RUSTC|RUSTFLAGS|CARGO_(BUILD|ENCODED|INCREMENTAL|PROFILE|TARGET))')
    {
        $callerEnvironment[$name] = [Environment]::GetEnvironmentVariable($name)
    }
}

$fingerprint = Get-SourceFingerprint
Write-Host "Building $($programs.Keys -join ', ') with one compiler job..."
try
{
    foreach ($name in $callerEnvironment.Keys) { Remove-Item -LiteralPath "Env:$name" }
    foreach ($name in $buildEnvironment.Keys) { Set-Item -LiteralPath "Env:$name" -Value $buildEnvironment[$name] }

    $rustcVersion = (Invoke-Tool $rustc @('--version')).Trim()
    $cargoVersion = (Invoke-Tool $cargo @('--version')).Trim()
    $toolchain = (Invoke-Tool $rustc @('--print=sysroot')).Trim()
    # Use the locked registry archive for an isolated path override. The desktop always sets
    # its own icon. Leave eframe's unused default artwork out of the portable executables.
    $registry = ConvertFrom-Json -InputObject (Invoke-Tool $cargo $metadataArguments)
    $original = @($registry.packages | Where-Object { $_.name -ceq 'eframe' })
    if ($original.Count -ne 1 -or $original[0].source -cne $cratesIo -or $original[0].version -cne '0.33.3')
    {
        throw 'Review the eframe version and source before packaging.'
    }
    # Cargo uses the staged path in crate identities. A per-run GUID changes all three binaries.
    $stage = 'target/rustcapx-eframe-v1'
    $stagedCrate = [IO.Path]::GetFullPath((Join-Path $repositoryRoot "$stage/eframe-0.33.3"))
    $manifestArgument = '"' + $original[0].manifest_path + '"'
    $stageArguments = @('-B', '-X', 'utf8', 'rust/tools/stage_eframe.py',
        '--manifest', $manifestArgument, '--out', $stage)
    $null = Invoke-Tool $python ($stageArguments + '--reuse-verified')
    $override = @('--config', "$stage/override.toml")
    $metadata = ConvertFrom-Json -InputObject (Invoke-Tool $cargo ($metadataArguments + $override))
    $staged = @($metadata.packages | Where-Object { $_.name -ceq 'eframe' })
    if ($staged.Count -ne 1 -or $staged[0].source -or $staged[0].version -cne '0.33.3' -or
        $staged[0].manifest_path -ne (Join-Path $stagedCrate 'Cargo.toml') -or
        $metadata.workspace_members -contains $staged[0].id)
    {
        throw 'Cargo did not resolve the staged eframe manifest.'
    }
    $messages = Invoke-Tool $cargo ($buildArguments + $override)
    $null = Invoke-Tool $python ($stageArguments + '--check')
}
finally
{
    foreach ($name in $buildEnvironment.Keys) { Remove-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue }
    foreach ($name in $callerEnvironment.Keys) { Set-Item -LiteralPath "Env:$name" -Value $callerEnvironment[$name] }
}

if ((Get-SourceFingerprint) -ne $fingerprint)
{
    throw 'Files in rust\ or the Cargo files changed during the build. Run the script again when nobody edits them.'
}

# What cargo compiled for this build. Artifacts for the programs lie below the folder of the target,
# those of build scripts and procedural macros do not.
$built = @{}
$compiled = @{}
$app = @($metadata.packages | Where-Object { $_.name -ceq 'rustcapx' })[0]
$mapDirectory = $null
$checkedEframe = $false
$cLibraries = @()
foreach ($line in ($messages -split "`n"))
{
    if (-not $line.StartsWith('{')) { continue }
    $message = ConvertFrom-Json -InputObject $line
    if ($message.reason -eq 'compiler-artifact')
    {
        $isInPrograms = $message.filenames[0].Contains("\$rustTarget\")
        if ($message.package_id -ceq $staged[0].id)
        {
            if (-not $isInPrograms -or $message.target.src_path -ne (Join-Path $stagedCrate 'src\lib.rs'))
            {
                throw 'Cargo used an unexpected eframe build input.'
            }
            $checkedEframe = $true
        }
        $compiled[$message.package_id] = $isInPrograms -or $compiled[$message.package_id]
        if ($message.executable -and $message.target.kind -contains 'bin')
        {
            $built[[System.IO.Path]::GetFileName($message.executable)] = $message.executable
        }
    }
    elseif ($message.reason -eq 'build-script-executed')
    {
        if ($message.package_id -ceq $app.id) { $mapDirectory = $message.out_dir }
        $cLibraries += @($message.linked_libs | Where-Object { $_ -match '^static' })
    }
}

if (-not $checkedEframe) { throw 'Missing staged eframe compiler artifact.' }
$packages = @{}
foreach ($package in $metadata.packages) { $packages[$package.id] = $package }
$version = $app.version
$crates = @(ConvertTo-OrdinalOrder @($compiled.Keys | Where-Object { $metadata.workspace_members -notcontains $_ }))
foreach ($id in $crates)
{
    if ($id -ceq $staged[0].id) { continue }
    if ($packages[$id].source -ne $cratesIo) { throw "This dependency does not come from crates.io: $id" }
}

# --- Contents -----------------------------------------------------------------------------------

$files = @{}
$programFacts = @()
foreach ($program in $programs.Keys)
{
    if (-not $built.ContainsKey($program)) { throw "cargo did not build $program." }
    $foreignInputs = @(Get-ForeignInputs $built[$program])
    if ($foreignInputs.Count -gt 0)
    {
        throw "$program was compiled from files outside rust\, whose license this package does not cover: " +
            ($foreignInputs -join ', ')
    }

    $bytes = [System.IO.File]::ReadAllBytes($built[$program])
    $header = Read-ProgramHeader $bytes $program
    $text = $latin1.GetString($bytes)

    if ($header.Subsystem -ne $programs[$program])
    {
        throw "$program has the PE subsystem $($header.Subsystem) instead of $($programs[$program])."
    }
    if ($header.IsManaged) { throw "$program is a .NET program." }
    if ($header.DelayImports) { throw "Review delay-loaded dependencies in $program." }
    if (-not $LlvmMingw -and ($header.Imports -like 'api-ms-win-crt-*'))
    {
        throw "$program uses the dynamic Windows CRT in a static MSVC package."
    }
    $foreignLibraries = @($header.Imports | Where-Object {
        $_ -notlike 'api-ms-win-*' -and $windowsLibraries -notcontains ($_ -replace '\.dll$') })
    if ($foreignLibraries.Count -gt 0)
    {
        throw "$program imports $($foreignLibraries -join ', '), which the package does not contain. If it is part of " +
            'Windows, add it to $windowsLibraries in this script.'
    }
    if ($text -match 'requestedExecutionLevel[^>]*(requireAdministrator|highestAvailable)')
    {
        throw "$program asks for administrator rights."
    }
    if ([regex]::Matches($text, 'This program cannot be run in DOS mode').Count -gt 1)
    {
        throw "$program contains another program."
    }
    if ($header.IsSigned) { throw "$program carries a signature that this script did not make." }

    if ($LlvmMingw)
    {
        $mapFile = Join-Path $mapDirectory ([IO.Path]::ChangeExtension($program, '.map'))
        $map = [IO.File]::ReadAllText($mapFile).Replace('\', '/')
        $startup = $mingwRoot.Replace('\', '/') + '/x86_64-w64-mingw32/lib/crt2.o:'
        if ($map.IndexOf($startup, $ignoreCase) -lt 0 -or
            $map -match '(?i)\b(libcmt|libvcruntime|libucrt|msvcrt)\.lib\b|/VC/Tools/MSVC/|/Windows Kits/' -or
            -not ($header.Imports -like 'api-ms-win-crt-*'))
        {
            throw "Unexpected startup or C runtime for $program. Inspect its private linker map."
        }
    }
    $files[$program] = $bytes
    $programFacts += "$program, x64, linker $($header.Linker), imports $($header.Imports -join ' ')"
}

$inventory = @("name`tversion`tused in`tlicense`trepository`tlicense files")
$licenseTexts = [System.Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
$noticeRoot = Join-Path $PSScriptRoot 'notices'
$supplements = ConvertFrom-Json -InputObject ([System.IO.File]::ReadAllText((Join-Path $noticeRoot 'manifest.json')))
$review = ConvertFrom-Json -InputObject ([System.IO.File]::ReadAllText((Join-Path $noticeRoot 'windows.json')))
if ($LlvmMingw)
{
    $row = ConvertFrom-Json -InputObject ([IO.File]::ReadAllText((Join-Path $noticeRoot 'gnullvm.json')))
    $review.PSObject.Properties.Remove('windows_x86_64_msvc 0.52.6')
    $review | Add-Member -MemberType NoteProperty -Name 'windows_x86_64_gnullvm 0.52.6' -Value $row.'windows_x86_64_gnullvm 0.52.6'
}
if (@($review.PSObject.Properties).Count -ne $crates.Count) { throw 'Review the Windows dependency list.' }
$checkedFonts = $false
foreach ($id in $crates)
{
    $package = $packages[$id]
    $label = "$($package.name) $($package.version)"
    $use = if ($compiled[$id]) { 'programs' } else { 'build only' }
    $pin = $review.PSObject.Properties[$label]
    if (-not $pin -or $pin.Name -cne $label -or $pin.Value.role -cne $use -or
        $pin.Value.license -cne $package.license -or $pin.Value.repository -cne $package.repository)
    {
        throw "Review the Windows dependency and license for $label."
    }
    $expected = $pin.Value.files.PSObject.Properties
    $directory = Split-Path -Parent $package.manifest_path
    $licenseFiles = @(ConvertTo-OrdinalOrder @(Get-LicenseFiles $directory))
    # Preserve reviewed headers verbatim, including the source comment markers.
    # Files are indexed by their original paths and one-based inclusive line ranges.
    $licenseFiles += @($expected | Where-Object { $_.Name.Contains('#') } | ForEach-Object { $_.Name })
    $credits = @{}
    $assetHashes = @{}
    if ($package.name -ceq 'epaint_default_fonts')
    {
        if ($package.version -cne '0.33.3' -or -not $compiled[$id] -or $checkedFonts)
        {
            throw "Review the bundled fonts and notices for $label."
        }
        $credits = Get-EguiFontCredits $directory ($latin1.GetString($files['rustcapx.exe']))
        $assetHashes = @{
            'fonts\Hack-Regular.txt' = '1b7cf37d5c48d3727717e5cce59235cce6a38df1c873c84b2481450460c8eed5'
            'fonts\OFL.txt' = '249ecf510c4a2aab3dade0d1ecfd87e1921b3e383c1efb8a7855197f93bda971'
            'fonts\UFL.txt' = '1e225c9a4a78fd83df28b9cc8fc39201aee7ce22fa798b97051abefd78a2984e'
            'fonts\emoji-icon-font-mit-license.txt' = 'c655c7118399c1858e4c3e1bc425803b64589bbe6a81872fef3481f26bdb3408'
        }
        foreach ($notice in $assetHashes.Keys)
        {
            if ($licenseFiles -cnotcontains $notice) { throw "Missing font notice for $label, $notice." }
        }
        $checkedFonts = $true
    }
    elseif ($package.name -ceq 'khronos_api')
    {
        # glutin's Windows builds generate bindings from these registries.
        # Their headers are separate from the gl-rs workspace license.
        if ($package.version -cne '3.1.0') { throw "Review the registry notices for $label." }
        $assetHashes = @{
            'api\xml\wgl.xml' = '53adc730f864543fc17a2181385dd27b69a60129c5fbec054bfd48b1487af1c2'
            'api_egl\api\egl.xml' = 'bd2073fc0fcb2ae970fa606f430d632b04487e7bf8c8c16db64b2516a9997e74'
        }
        $licenseFiles += @(ConvertTo-OrdinalOrder @($assetHashes.Keys))
    }
    foreach ($relative in $licenseFiles)
    {
        $path = $relative.Replace('\', '/')
        if ($path.Contains('#'))
        {
            if ($path -cnotmatch '^((?:[\w-]+/)*[\w.-]+\.(?:rs|md|toml|toml\.orig))#L(\d+)-L(\d+)$')
            {
                throw "Invalid source notice for $label, $path."
            }
            $first = [int]$Matches[2]
            $last = [int]$Matches[3]
            $lines = [System.IO.File]::ReadAllLines((Join-Path $directory $Matches[1]))
            if ($first -lt 1 -or $first -gt $last -or $last -gt $lines.Length)
            {
                throw "Invalid source range for $label, $path."
            }
            $text = ($lines[($first - 1)..($last - 1)] -join "`n").Trim()
        }
        else
        {
            $text = [System.IO.File]::ReadAllText((Join-Path $directory $relative)).Replace("`r`n", "`n").Trim()
        }
        if ($assetHashes.ContainsKey($relative))
        {
            if ($credits.ContainsKey($relative)) { $text = $credits[$relative] + "`n`n" + $text }
            if ($package.name -ceq 'khronos_api')
            {
                # The EGL comment ends with --> and the WGL header with a row of dashes.
                $text = [regex]::Match($text, '(?s)Copyright \(c\).*?(?=\n\s*--[>-])').Value.Trim()
            }
        }
        $actual = Get-Sha256 ([System.IO.MemoryStream]::new($utf8.GetBytes($text)))
        if (-not $text -or -not $expected[$path] -or $expected[$path].Name -cne $path -or
            $expected[$path].Value -cne $actual -or ($assetHashes.ContainsKey($relative) -and $actual -cne $assetHashes[$relative]))
        {
            throw "Review the notice for $label, $path."
        }
        if (-not $licenseTexts.ContainsKey($text)) { $licenseTexts[$text] = @() }
        $licenseTexts[$text] += "$label, $path"
    }

    # A workspace license must match the crate's VCS revision. A separate
    # project's license is linked by a reviewed excerpt from the parent crate.
    $entries = @($supplements | Where-Object { $_.crates -ccontains "$($package.name)-$($package.version)" })
    if ($entries.Count -gt 0)
    {
        $vcs = ConvertFrom-Json -InputObject ([System.IO.File]::ReadAllText((Join-Path $directory '.cargo_vcs_info.json')))
        foreach ($entry in $entries)
        {
            $component = $null -ne $entry.PSObject.Properties['evidence']
            $path = if ($component) { "component/$($entry.file)" } else { "repo/$($entry.file)" }
            if ($entry.file -cnotmatch '^[a-z0-9-]+-(?:LICENSE(-MIT|-APACHE)?|NOTICE)\.txt$' -or
                $entry.revision -cnotmatch '^[a-f0-9]{40}$' -or
                $entry.source -cnotmatch "^https://raw\.githubusercontent\.com/[\w.-]+/[\w.-]+/$($entry.revision)/\S+$" -or
                (-not $component -and $entry.revision -cne $vcs.git.sha1) -or
                ($component -and $licenseFiles -cnotcontains $entry.evidence) -or -not $expected[$path])
            {
                throw "License provenance mismatch for $label."
            }
            $text = [System.IO.File]::ReadAllText((Join-Path $noticeRoot $entry.file)).Replace("`r`n", "`n")
            $actual = Get-Sha256 ([System.IO.MemoryStream]::new($utf8.GetBytes($text)))
            if ($actual -cne $entry.sha256) { throw "License checksum mismatch for $label." }
            $text = $text.Trim()
            $actual = Get-Sha256 ([System.IO.MemoryStream]::new($utf8.GetBytes($text)))
            if ($actual -cne $expected[$path].Value -or $licenseFiles -ccontains $path)
            {
                throw "Review the supplement for $label, $path."
            }
            if (-not $licenseTexts.ContainsKey($text)) { $licenseTexts[$text] = @() }
            $licenseTexts[$text] += "$label, $($entry.source)"
            $licenseFiles += $path
        }
    }
    if ($licenseFiles.Count -ne @($expected).Count) { throw "Missing notice for $label." }
    $inventory += @($package.name, $package.version, $use, $package.license, $package.repository,
        ($licenseFiles -join ' ')) -join "`t"
    # Texts in subfolders cover bundled parts, such as fonts, and not the crate itself.
    if (@($licenseFiles -match '^(licen[cs]e|copying|unlicense)[^/\\#]*$').Count -eq 0 -and
        @($licenseFiles -match '^repo/').Count -eq 0)
    {
        throw "Missing crate-level license for $label."
    }
}

if (-not $checkedFonts) { throw 'Review the missing epaint_default_fonts dependency.' }

$eframeChange = 'eframe 0.33.3: omitted data/icon.png and disabled the fallback icon in native/epi_integration.rs.'
$runtimeText = if ($LlvmMingw)
{
    $body = [IO.File]::ReadAllText((Join-Path $noticeRoot 'llvm-mingw-NOTICE.txt')).Replace("`r`n", "`n")
    if ((Get-Sha256 ([IO.MemoryStream]::new($utf8.GetBytes($body)))) -cne '6eb7ad7f8c5e2cfc6ca6fb52c295b965f77ac3b7f8f449398124e66774a1700f')
    {
        throw 'Review the LLVM-MinGW notices.'
    }
    'Built with LLVM-MinGW UCRT 20261117 x64. Windows supplies the Universal C Runtime.'
    $body.Trim()
}
else { 'The programs include the static C runtime of Visual Studio, which has license terms of its own.' }

$notices = @(
    "Third-party licenses of RustCapX $version"
    $eframeChange
    ''
    'Collected from the source packages and pinned upstream revisions in this build.'
    'DEPENDENCIES.tsv lists every crate with its declared license. Legal review remains open.'
    'Source ranges are inclusive. Cargo author entries identify package authors only.'
    'A component URL identifies the source of its notice. Some crates cite no exact component revision.'
    ''
    'See RUST-STD-COPYRIGHT.html for the Rust standard library and LICENSE for the project.'
    $runtimeText
    ''
    # Upstream credits are separate from the per-crate inventory. Keep them
    # in this file so existing updaters still receive exactly fifteen files.
    foreach ($file in 'capframex-NOTICE.txt', 'presentmon-LICENSE.txt')
    {
        $text = [IO.File]::ReadAllText((Join-Path $noticeRoot $file)).Replace("`r`n", "`n")
        if ([string]::IsNullOrWhiteSpace($text)) { throw "Missing upstream credit in $file." }
        $text.TrimEnd("`n")
        ''
    }
    'Crates for which the package still lacks a license text'
    'none'
)
$fontNotice = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot 'fonts\OFL-HostGrotesk.txt'))
$notices += @('', ('=' * 100), 'Host Grotesk 1.003, static text and semibold instances', '', $fontNotice.Trim())
foreach ($entry in $licenseTexts.GetEnumerator())
{
    $notices += @('', ('=' * 100)) + $entry.Value + @(('-' * 100), '', $entry.Key)
}

$openPoints = if ($isSigned)
{
    'Hardware validation and redistribution review remain open. The signature covers the three programs, not the other files.'
}
else { 'Local build. Signing, hardware validation and redistribution review remain open.' }

$buildInfo = @(
    "RustCapX $version, $kind preview"
    ''
    $openPoints
    ''
    "Base commit: $commit"
    "Source fingerprint: $fingerprint"
    "Compiler: $rustcVersion"
    "Cargo: $cargoVersion"
    $targetInfo
    $eframeChange
    "Other C libraries linked statically: $(if ($cLibraries.Count -gt 0) { $cLibraries -join ', ' } else { 'none' })"
    "Authenticode publisher: $publisher"
    ''
) + $programFacts + @(
    ''
    'SHA-256 of the programs without a signature (Authenticode hash). Signing does not change it.'
) + @($programs.Keys | ForEach-Object { "$(Get-ImageHash $files[$_] $_)  $_" })

$files['LICENSE'] = [System.IO.File]::ReadAllBytes((Join-Path $repositoryRoot 'LICENSE'))
$files['README.md'] = [System.IO.File]::ReadAllBytes((Join-Path $PSScriptRoot 'README.md'))
$files['PACKAGING.md'] = [System.IO.File]::ReadAllBytes((Join-Path $PSScriptRoot 'PACKAGING.md'))
foreach ($guide in @('DEVELOPER_KIT.md', 'WINDOWS_VALIDATION.md', 'SOURCE_BUNDLE.md')) {
    $files[$guide] = [System.IO.File]::ReadAllBytes((Join-Path $PSScriptRoot $guide))
}
$files['Cargo.lock'] = [System.IO.File]::ReadAllBytes((Join-Path $repositoryRoot 'Cargo.lock'))
$standardLibraryNotice = Join-Path $toolchain 'share\doc\rust\COPYRIGHT-library.html'
$files['RUST-STD-COPYRIGHT.html'] = [System.IO.File]::ReadAllBytes($standardLibraryNotice)
$files['DEPENDENCIES.tsv'] = $utf8.GetBytes(($inventory -join "`n") + "`n")
$files['THIRD-PARTY-LICENSES.txt'] = $utf8.GetBytes(($notices -join "`n") + "`n")
$files['BUILD-INFO.txt'] = $utf8.GetBytes(($buildInfo -join "`n") + "`n")

# A path can be spelled with single or double backslashes or with slashes, in UTF-8 or UTF-16.
$spellings = foreach ($folder in $localFolders.Keys)
{
    foreach ($path in $folder, $folder.Replace('\', '\\'), $folder.Replace('\', '/'))
    {
        foreach ($encoding in $utf8, [System.Text.Encoding]::Unicode)
        {
            [regex]::Escape($latin1.GetString($encoding.GetBytes($path)))
        }
    }
}
$localPath = [regex]::new(($spellings -join '|'), 'IgnoreCase, CultureInvariant')
foreach ($name in $files.Keys)
{
    if ($localPath.IsMatch($latin1.GetString($files[$name])))
    {
        throw "$name contains the path of a folder on this PC: $($localFolders.Keys -join ', ')"
    }
}

# --- Signature ----------------------------------------------------------------------------------

$started = [DateTime]::UtcNow.ToString('yyyyMMdd-HHmmss', [System.Globalization.CultureInfo]::InvariantCulture)
$run = Join-Path $outputPath "$started-$([Guid]::NewGuid().ToString('N').Substring(0, 8))"
if (Test-Path -LiteralPath $run) { throw "The folder of this run exists already: $run" }

# The key is used last, for programs that passed every check above. The hashes below are those of the
# signed bytes. After a failure only the folder "signing" is left, without a package.
if ($isSigned)
{
    $signingFolder = Join-Path $run 'signing'
    [void][System.IO.Directory]::CreateDirectory($signingFolder)
    $checkedPrograms = @{}
    foreach ($program in $programs.Keys) { $checkedPrograms[$program] = $files[$program] }
    Write-Host 'Signing copies of the programs. Windows may ask for the PIN of the key...'
    $signedPrograms = Add-Signature $checkedPrograms $signingFolder $signTool $publisher $timestampServer
    foreach ($program in $programs.Keys) { $files[$program] = $signedPrograms[$program] }
}

# --- Staging and ZIP ----------------------------------------------------------------------------

$hashes = @{}
foreach ($name in $files.Keys) { $hashes[$name] = Get-Sha256 ([System.IO.MemoryStream]::new($files[$name])) }
$checksums = foreach ($name in (ConvertTo-OrdinalOrder @($files.Keys))) { "$($hashes[$name])  $name" }
$files['SHA256SUMS.txt'] = $utf8.GetBytes(($checksums -join "`n") + "`n")
$hashes['SHA256SUMS.txt'] = Get-Sha256 ([System.IO.MemoryStream]::new($files['SHA256SUMS.txt']))
$names = @(ConvertTo-OrdinalOrder @($files.Keys))

$folder = "rustcapx-$version-x64-$kind-preview"
$stage = Join-Path $run $folder
[void][System.IO.Directory]::CreateDirectory($stage)
foreach ($name in $names) { Write-NewFile (Join-Path $stage $name) $files[$name] }

$staged = @(Get-ChildItem -LiteralPath $stage -Recurse -Force |
    ForEach-Object { $_.FullName.Substring($stage.Length + 1) })
if (Compare-Object $names $staged -CaseSensitive) { throw "Unexpected contents in $stage" }

Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$zip = Join-Path $run "$folder.zip"
$unchecked = "$zip.unchecked"
$stream = New-Object System.IO.FileStream($unchecked, [System.IO.FileMode]::CreateNew, [System.IO.FileAccess]::Write)
try
{
    $archive = [System.IO.Compression.ZipArchive]::new($stream, [System.IO.Compression.ZipArchiveMode]::Create)
    try
    {
        foreach ($name in $names)
        {
            $entry = $archive.CreateEntry("$folder/$name", [System.IO.Compression.CompressionLevel]::Optimal)
            $entry.LastWriteTime = $timestamp
            $source = [System.IO.File]::OpenRead((Join-Path $stage $name))
            try
            {
                $destination = $entry.Open()
                try { $source.CopyTo($destination) }
                finally { $destination.Dispose() }
            }
            finally
            {
                $source.Dispose()
            }
        }
    }
    finally
    {
        $archive.Dispose()
    }
}
finally
{
    $stream.Dispose()
}

$archive = [System.IO.Compression.ZipFile]::OpenRead($unchecked)
try
{
    $entries = @($archive.Entries)
    $expected = @($names | ForEach-Object { "$folder/$_" })
    if (Compare-Object $expected @($entries | ForEach-Object { $_.FullName }) -CaseSensitive)
    {
        throw "Unexpected contents in $unchecked"
    }
    foreach ($entry in $entries)
    {
        $content = $entry.Open()
        try
        {
            if ((Get-Sha256 $content) -ne $hashes[$entry.Name])
            {
                throw "The ZIP has other contents than the checked file: $($entry.FullName)"
            }
        }
        finally
        {
            $content.Dispose()
        }
    }
}
finally
{
    $archive.Dispose()
}

# Only a ZIP that passed gets its final name. File.Move fails if that name exists.
[System.IO.File]::Move($unchecked, $zip)
$stream = [System.IO.File]::OpenRead($zip)
try { $zipHash = Get-Sha256 $stream }
finally { $stream.Dispose() }
Write-NewFile "$zip.sha256" ($utf8.GetBytes("$zipHash  $folder.zip`n"))

if ($isSigned) { Write-Host "Preview with programs signed by $publisher. Its licenses are not cleared for redistribution." }
else { Write-Host 'Unsigned local preview. Its licenses are not cleared for redistribution.' }
Write-Host "SHA-256 $zipHash"
Write-Output $zip
