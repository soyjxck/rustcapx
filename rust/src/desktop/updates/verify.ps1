# Embedded in the desktop. All paths and release values arrive as data, never commands.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
Import-Module ($PSHOME + '\Modules\Microsoft.PowerShell.Security\Microsoft.PowerShell.Security.psd1')
[void][Reflection.Assembly]::Load('System.IO.Compression, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b77a5c561934e089')

# CNG ECCPUBLICBLOB. This pin travels inside rustcapx.exe, never in release metadata.
$rustCapXPublicKey = 'RUNTMSAAAADsk9XiIaQWazvCEBmgPAtCtte3P/xqjUTK9Qy1cAPCkCRzXPD+CMIFhSCZL7YvQDMh9i17WN5zA++SPGelvgHX'

function Confirm-ProjectSignature($Stream, [string]$Work) {
    $path = Get-UpdatePath ([IO.Path]::Combine($Work, 'payload.sig')) $false
    $inputFile = [IO.File]::OpenRead($path)
    try {
        if ($inputFile.Length -ne 64) { throw 'Invalid project signature size' }
        $signature = [byte[]]::new(64)
        if ($inputFile.Read($signature, 0, 64) -ne 64) { throw 'Short project signature' }
    } finally { $inputFile.Dispose() }
    $key = [Security.Cryptography.CngKey]::Import(
        [Convert]::FromBase64String($rustCapXPublicKey), [Security.Cryptography.CngKeyBlobFormat]::EccPublicBlob)
    try {
        $verifier = [Security.Cryptography.ECDsaCng]::new($key)
        try {
            $verifier.HashAlgorithm = [Security.Cryptography.CngAlgorithm]::Sha256
            $Stream.Position = 0
            if (!$verifier.VerifyData($Stream, $signature)) { throw 'Invalid project signature' }
        } finally { $verifier.Dispose() }
    } finally { $key.Dispose() }
}

function Test-UpdateElevation {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    try {
        $principal = [Security.Principal.WindowsPrincipal]::new($identity)
        return $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    } finally { $identity.Dispose() }
}

function Get-UpdateSignature([string]$Path) {
    Microsoft.PowerShell.Security\Get-AuthenticodeSignature -LiteralPath $Path
}

function Get-UpdateVersionInfo([string]$Path) {
    [Diagnostics.FileVersionInfo]::GetVersionInfo($Path)
}

function Confirm-UpdateChain($Certificate) {
    # As in tools/verify_signing.ps1, Windows checks dates against the embedded
    # timestamp. Also require a non-self-signed code signer and online revocation.
    $chain = [Security.Cryptography.X509Certificates.X509Chain]::new()
    try {
        $policy = $chain.ChainPolicy
        $policy.RevocationMode = 'Online'
        $policy.RevocationFlag = 'ExcludeRoot'
        $policy.VerificationFlags = 'IgnoreNotTimeValid'
        $policy.UrlRetrievalTimeout = [TimeSpan]::FromSeconds(15)
        [void]$policy.ApplicationPolicy.Add([Security.Cryptography.Oid]::new('1.3.6.1.5.5.7.3.3'))
        if (!$chain.Build($Certificate) -or $chain.ChainElements.Count -lt 2) {
            throw 'Untrusted code signing certificate'
        }
    } finally { $chain.Dispose() }
}

function Get-UpdatePublisher([string]$Path, $Installed) {
    $sig = Get-UpdateSignature $Path
    if ($sig -and [string]$sig.Status -ceq 'NotSigned' -and !$sig.SignerCertificate) {
        if ($Installed -and $Installed.Identity) { throw 'Expected a valid embedded signature and timestamp' }
        return @{ Identity = ''; Thumbprint = 'none' }
    }
    if (!$sig -or [string]$sig.Status -cne 'Valid' -or [string]$sig.SignatureType -cne 'Authenticode' -or
        !$sig.SignerCertificate -or !$sig.TimeStamperCertificate) {
        throw 'Expected a valid embedded signature and timestamp'
    }
    $cert = $sig.SignerCertificate
    $identity = [Convert]::ToBase64String($cert.RawData)
    if (!$identity -or $cert.Thumbprint -cnotmatch '\A[0-9A-F]{40}\z') {
        throw 'Missing publisher identity'
    }
    if (!$Installed -or !$Installed.Identity) {
        Confirm-UpdateChain $cert
    } elseif (!$identity.Equals($Installed.Identity) -or !$cert.Thumbprint.Equals($Installed.Thumbprint)) {
        throw 'Publisher certificate changed'
    }

    return @{ Identity = $identity; Thumbprint = $cert.Thumbprint }
}

function Confirm-UpdateProgram([string]$Path, [string]$Name, $Installed, [string]$Version) {
    $publisher = Get-UpdatePublisher $Path $Installed
    $info = Get-UpdateVersionInfo $Path
    $product = '{0}.{1}.{2}' -f $info.ProductMajorPart, $info.ProductMinorPart, $info.ProductBuildPart
    $file = '{0}.{1}.{2}' -f $info.FileMajorPart, $info.FileMinorPart, $info.FileBuildPart
    if (!$info.ProductName.Equals('RustCapX') -or !$info.OriginalFilename.Equals($Name) -or
        !$info.FileVersion.Equals($file) -or !$info.ProductVersion.Equals($product) -or
        $info.ProductPrivatePart -ne 0 -or $info.FilePrivatePart -ne 0 -or !$file.Equals($product) -or
        ($null -ne $Installed -and !$product.Equals($Version))) {
        throw 'Unexpected RustCapX program or version'
    }
    $publisher.Version = [version]$product
    return $publisher
}

function Get-UpdatePath([string]$Path, [bool]$Directory) {
    if ($Path -cnotmatch '\A[A-Za-z]:[\\/][^:]+\z') { throw 'Expected a local absolute path' }
    $full = [IO.Path]::GetFullPath($Path)
    $part = $full
    while ($part) {
        $attributes = [IO.File]::GetAttributes($part)
        if (($attributes -band [IO.FileAttributes]::ReparsePoint) -or
            [bool]($attributes -band [IO.FileAttributes]::Directory) -ne $Directory) {
            throw 'Unexpected path type or redirected path'
        }
        $part = [IO.Path]::GetDirectoryName($part)
        $Directory = $true
    }
    return $full
}

function Get-UpdateDigest($Stream) {
    $hash = [Security.Cryptography.SHA256]::Create()
    try {
        return [BitConverter]::ToString($hash.ComputeHash($Stream)).Replace('-', '').ToLowerInvariant()
    } finally { $hash.Dispose() }
}

function Confirm-UpdateDirectory($Stream, [int]$Count) {
    # Both RustCapX packagers write one ordinary uncommented ZIP. Bound its
    # central directory before ZipArchive materializes the entry collection.
    $Stream.Position = $Stream.Length - 22
    $reader = [IO.BinaryReader]::new($Stream, [Text.Encoding]::UTF8, $true)
    try {
        if ($reader.ReadUInt32() -ne 0x06054b50 -or $reader.ReadUInt32() -ne 0 -or
            $reader.ReadUInt16() -ne $Count -or $reader.ReadUInt16() -ne $Count) {
            throw 'Unexpected ZIP directory'
        }
        $size = $reader.ReadUInt32()
        if ($size -gt 16KB -or [long]$reader.ReadUInt32() + $size -ne $Stream.Length - 22 -or
            $reader.ReadUInt16() -ne 0) {
            throw 'Unexpected ZIP bounds'
        }
    } finally { $reader.Dispose() }
    $Stream.Position = 0
}

function Copy-UpdateEntry($Entry, [string]$Path) {
    $source = $Entry.Open()
    try {
        $output = [IO.File]::Open($Path, 'CreateNew', 'Write', 'None')
        try {
            $buffer = [byte[]]::new(65536)
            $remaining = $Entry.Length
            while (($count = $source.Read($buffer, 0, $buffer.Length)) -gt 0) {
                $remaining -= $count
                if ($remaining -lt 0) { throw 'Extra decompressed data' }
                $output.Write($buffer, 0, $count)
            }
            if ($remaining -ne 0) { throw 'Truncated ZIP entry' }
        } finally { $output.Dispose() }
    } finally { $source.Dispose() }
}

function Confirm-RustCapXUpdate {
    if (Test-UpdateElevation) { throw 'Updates require a non-elevated desktop' }
    $kind = $env:RUSTCAPX_UPDATE_KIND
    if ($kind -cnotin 'signed', 'unsigned') { throw 'Unexpected Windows signing mode' }
    $version = $env:RUSTCAPX_UPDATE_VERSION
    $digest = $env:RUSTCAPX_UPDATE_SHA256
    if (!$version -or $version -cnotmatch '\A(0|[1-9][0-9]{0,4})(\.(0|[1-9][0-9]{0,4})){2}\z' -or
        !$digest -or $digest -cnotmatch '\A[0-9a-f]{64}\z') {
        throw 'Invalid update version or digest'
    }
    foreach ($component in $version.Split('.')) {
        if ([int]$component -gt 65535) { throw 'Invalid version component' }
    }
    $current = Get-UpdatePath $env:RUSTCAPX_UPDATE_CURRENT $false
    $work = Get-UpdatePath $env:RUSTCAPX_UPDATE_WORK $true
    $zip = Get-UpdatePath ([IO.Path]::Combine($work, 'payload.zip')) $false
    $next = [IO.Path]::Combine($work, 'next')
    if ([IO.Directory]::Exists($next) -or [IO.File]::Exists($next)) { throw 'Staging folder exists' }

    $programs = 'rustcapx.exe', 'rustcapx-cli.exe', 'rustcapx-mcp.exe'
    [string[]]$files = $programs + @(
        'README.md', 'PACKAGING.md', 'DEVELOPER_KIT.md', 'WINDOWS_VALIDATION.md',
        'SOURCE_BUNDLE.md', 'Cargo.lock', 'LICENSE', 'THIRD-PARTY-LICENSES.txt',
        'RUST-STD-COPYRIGHT.html', 'DEPENDENCIES.tsv', 'BUILD-INFO.txt', 'SHA256SUMS.txt'
    )
    [Array]::Sort($files, [StringComparer]::Ordinal)
    $locks = [Collections.Generic.List[IO.Stream]]::new()
    try {
        $locks.Add([IO.File]::OpenRead($current))
        $installed = Confirm-UpdateProgram $current 'rustcapx.exe' $null ''
        if ([version]$version -le $installed.Version) { throw 'Expected a newer version' }

        $stream = [IO.File]::OpenRead($zip)
        $locks.Add($stream)
        if ($stream.Length -lt 22 -or $stream.Length -gt 64MB) { throw 'Unexpected ZIP size' }
        if (!(Get-UpdateDigest $stream).Equals($digest)) { throw 'Release digest mismatch' }
        # Verify the complete, locked archive before parsing any ZIP entries.
        Confirm-ProjectSignature $stream $work
        Confirm-UpdateDirectory $stream $files.Length
        $archive = [IO.Compression.ZipArchive]::new($stream, 'Read', $true)
        try {
            $entries = [Collections.Generic.Dictionary[string,object]]::new([StringComparer]::Ordinal)
            $prefix = 'rustcapx-' + $version + '-x64-' + $kind + '-preview/'
            $total = 0L
            foreach ($entry in $archive.Entries) {
                $total += $entry.Length
                if ($entry.Length -le 0 -or $total -ge 256MB -or
                    ($entry.ExternalAttributes -band 0x410) -or
                    ($entry.ExternalAttributes -band 0xf0000000) -notin @(0, 0x80000000)) {
                    throw 'Unexpected ZIP entry size or type'
                }
                if ($entries.ContainsKey($entry.FullName)) { throw 'Duplicate ZIP entry' }
                $entries.Add($entry.FullName, $entry)
            }
            if ($entries.Count -ne $files.Length) { throw 'Unexpected ZIP inventory' }
            foreach ($name in $files) {
                if (!$entries.ContainsKey($prefix + $name)) { throw 'Missing package file' }
            }
            if ($entries[$prefix + 'SHA256SUMS.txt'].Length -gt 4KB -or
                $entries[$prefix + 'BUILD-INFO.txt'].Length -gt 64KB) { throw 'Oversized metadata' }

            # Only compile-time names reach the filesystem. Keep each extracted file
            # read-locked through checksum, signature and version checks.
            [void][IO.Directory]::CreateDirectory($next)
            $next = Get-UpdatePath $next $true
            $manifest = [Text.StringBuilder]::new()
            foreach ($name in $files) {
                $path = [IO.Path]::Combine($next, $name)
                Copy-UpdateEntry $entries[$prefix + $name] $path
                $file = [IO.File]::OpenRead((Get-UpdatePath $path $false))
                $locks.Add($file)
                if ($name -cne 'SHA256SUMS.txt') {
                    [void]$manifest.Append((Get-UpdateDigest $file) + '  ' + $name + [char]10)
                } else { $receipt = Get-UpdateDigest $file }
            }
        } finally { $archive.Dispose() }

        $utf8 = [Text.UTF8Encoding]::new($false, $true)
        $sums = $utf8.GetString([IO.File]::ReadAllBytes([IO.Path]::Combine($next, 'SHA256SUMS.txt')))
        if (!$sums.Equals($manifest.ToString())) { throw 'Package checksum mismatch' }
        $info = [IO.File]::ReadAllLines([IO.Path]::Combine($next, 'BUILD-INFO.txt'), $utf8)
        $publishers = @($info -imatch '^Authenticode publisher:')
        $publisher = $installed
        foreach ($name in $programs) {
            $checked = Confirm-UpdateProgram ([IO.Path]::Combine($next, $name)) $name $publisher $version
            if (($kind -ceq 'signed') -ne [bool]$checked.Identity) { throw 'Unexpected embedded signature' }
            # A first Authenticode release establishes the publisher for the other two files.
            $publisher = $checked
        }
        if (!$info[0].Equals('RustCapX ' + $version + ', ' + $kind + ' preview') -or
            $publishers.Count -ne 1 -or !$publishers[0].Equals('Authenticode publisher: ' + $publisher.Thumbprint)) {
            throw 'Unexpected package identity'
        }
        # The installer rechecks this digest and uses the manifest it just authenticated.
        $receipt
    } finally {
        foreach ($handle in $locks) { $handle.Dispose() }
    }
}

Confirm-RustCapXUpdate
