#requires -Version 5.1
# Offline checks with inert bytes and synthetic signature and resource records.
# Mock Authenticode and resources. Project signatures and ZIP streams are real.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
$scriptPath = Join-Path $root 'rust\src\desktop\updates\verify.ps1'
$code = [IO.File]::ReadAllText($scriptPath)
if ($code.Length -gt 14500 -or $code -cmatch '[^\x00-\x7f]' -or
    $code -cnotmatch '\nConfirm-RustCapXUpdate\s*\z') { throw 'Unexpected embedded script' }
. ([scriptblock]::Create(($code -creplace '\nConfirm-RustCapXUpdate\s*\z', '')))

# Use a disposable CNG key for the test fixtures, never the release key.
$testSigner = [Security.Cryptography.ECDsaCng]::new(256)
$testSigner.HashAlgorithm = [Security.Cryptography.CngAlgorithm]::Sha256
$format = [Security.Cryptography.CngKeyBlobFormat]::EccPublicBlob
$pin = [Security.Cryptography.CngKey]::Import([Convert]::FromBase64String($rustCapXPublicKey), $format)
try {
    if ($pin.Algorithm.Algorithm -cne 'ECDSA_P256') { throw 'Expected P-256 project pin' }
} finally { $pin.Dispose() }
$rustCapXPublicKey = [Convert]::ToBase64String($testSigner.Key.Export($format))

function Test-UpdateElevation { return $case -eq 'administrator' }

function Confirm-UpdateChain($Certificate) {
    $calls.Add('chain')
    if ($case -eq 'invalid-chain') { throw 'Untrusted code signing certificate' }
}

function Get-UpdateSignature([string]$Path) {
    $installed = $Path -ceq $current
    $name = [IO.Path]::GetFileName($Path)
    $calls.Add($Path)
    if (($installed -and $Case -in 'free', 'opt-in-windows', 'mixed-free') -or
        (!$installed -and $env:RUSTCAPX_UPDATE_KIND -ceq 'unsigned' -and
         !($Case -eq 'mixed-free' -and $name -ceq 'rustcapx-cli.exe'))) {
        return @{ Status = 'NotSigned'; SignerCertificate = $null }
    }
    $cert = @{ Thumbprint = 'A' * 40; RawData = [byte[]](1, 2, 3) }
    $sig = @{
        SignatureType = 'Authenticode'; Status = 'Valid'
        SignerCertificate = $cert; TimeStamperCertificate = 'timestamp'
    }
    if ($installed) {
        switch ($case) {
            'unsigned-installed' { $sig.SignerCertificate = $null }
            'untrusted-installed' { $sig.Status = 'NotTrusted' }
            'untimed-installed' { $sig.TimeStamperCertificate = $null }
        }
    } else {
        if ($name -ceq 'rustcapx-mcp.exe') {
            switch ($case) {
                'unsigned' { $sig.Status = 'NotSigned' }
                'catalog' { $sig.SignatureType = 'Catalog' }
                'untimed' { $sig.TimeStamperCertificate = $null }
                'different-cert' { $cert.RawData = [byte[]](4, 5, 6) }
                'different-thumbprint' { $cert.Thumbprint = 'B' * 40 }
            }
        }
    }
    return $sig
}

function Get-UpdateVersionInfo([string]$Path) {
    $name = [IO.Path]::GetFileName($Path)
    $v = if ($Path -ceq $current) { '0.2.9' } else { '0.2.10' }
    $patch = ([version]$v).Build
    $fields = @{
        OriginalFilename = $name; ProductName = 'RustCapX'; FileVersion = $v; ProductVersion = $v
        ProductMajorPart = 0; ProductMinorPart = 2; ProductBuildPart = $patch; ProductPrivatePart = 0
        FileMajorPart = 0; FileMinorPart = 2; FileBuildPart = $patch; FilePrivatePart = 0
    }
    if ($name -ceq 'rustcapx-cli.exe') {
        switch ($case) {
            'product' { $fields.ProductName = 'Other' }
            'filename' { $fields.OriginalFilename = 'rustcapx.exe' }
            'version-text' { $fields.ProductVersion = '0.2.11' }
            'version-number' { $fields.FileBuildPart = 9 }
            'mixed-release' {
                $fields.ProductVersion = $fields.FileVersion = '0.2.9'
                $fields.FileBuildPart = $fields.ProductBuildPart = 9
            }
            'revision' { $fields.FilePrivatePart = 1 }
        }
    }
    return $fields
}

function Get-SampleHash([byte[]]$Data) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try { return [BitConverter]::ToString($sha.ComputeHash($Data)).Replace('-', '').ToLowerInvariant() }
    finally { $sha.Dispose() }
}

function New-UpdateSample([string]$ZipPath) {
    $prefix = 'rustcapx-0.2.10-x64-' + $env:RUSTCAPX_UPDATE_KIND + '-preview/'
    if ($case -eq 'wrong-root') { $prefix = 'rustcapx-0.2.10-x64-unsigned-preview/' }
    $id = if ($env:RUSTCAPX_UPDATE_KIND -ceq 'unsigned') { 'none' } else { 'A' * 40 }
    if ($case -eq 'publisher') { $id = 'B' * 40 }
    $lf = [char]10
    $info = 'RustCapX 0.2.10, ' + $env:RUSTCAPX_UPDATE_KIND + ' preview' + $lf + $lf + 'Authenticode publisher: ' + $id + $lf
    if ($case -eq 'duplicate-publisher') { $info += 'Authenticode publisher: ' + $id + $lf }
    if ($case -eq 'unsigned-title') { $info = $info.Replace('signed preview', 'unsigned preview') }
    if ($case -eq 'huge-info') { $info += 'X' * 65537 }

    $manifest = ''
    $files = [ordered]@{}
    foreach ($name in $sorted) {
        $value = if ($name -ceq 'BUILD-INFO.txt') { $info } else { 'data-' + $name }
        $files[$name] = [Text.Encoding]::UTF8.GetBytes($value)
        $manifest += (Get-SampleHash $files[$name]) + '  ' + $name + $lf
    }
    switch ($case) {
        'edited' { $files['rustcapx.exe'] = [byte[]](88, 89) }
        'partial' { $manifest = $manifest.Split([char]10)[0] + $lf }
        'extra-line' { $manifest += $manifest.Split([char]10)[0] + $lf }
        'missing' { $files.Remove('LICENSE') }
        'extra' { $files['extra.txt'] = [byte[]](1) }
        'empty' { $files['LICENSE'] = [byte[]]::new(0) }
    }
    $files['SHA256SUMS.txt'] = [Text.Encoding]::UTF8.GetBytes($manifest)
    $stream = [IO.File]::Open($ZipPath, 'CreateNew', 'Write', 'None')
    try {
        $zip = [IO.Compression.ZipArchive]::new($stream, 'Create', $true)
        try {
            foreach ($key in $files.Keys) {
                $leaf = $key
                if ($key -ceq 'LICENSE') {
                    switch ($case) {
                        'traversal' { $leaf = '../LICENSE' }
                        'duplicate' { $leaf = 'README.md' }
                        'case-change' { $leaf = 'license' }
                        'subfolder' { $leaf = 'data/LICENSE' }
                    }
                }
                $entry = $zip.CreateEntry($prefix + $leaf)
                if ($case -eq 'unix') { $entry.ExternalAttributes = 0x81a40000 }
                if ($case -eq 'link' -and $key -ceq 'LICENSE') { $entry.ExternalAttributes = 0xa1ff0000 }
                $output = $entry.Open()
                try { $output.Write($files[$key], 0, $files[$key].Length) }
                finally { $output.Dispose() }
            }
        } finally { $zip.Dispose() }
    } finally { $stream.Dispose() }

    if ($case -in @('oversized', 'shorter', 'longer', 'bad-bounds')) {
        # Override the first entry's declared length without allocating a large file.
        $bytes = [IO.File]::ReadAllBytes($ZipPath)
        $index = [BitConverter]::ToInt32($bytes, $bytes.Length - 6)
        $length = [BitConverter]::ToInt32($bytes, $index + 24)
        $offset = $index + 24
        switch ($case) {
            'oversized' { $length = 256MB }
            'shorter' { $length -= 1 }
            'longer' { $length += 1 }
            'bad-bounds' { $offset = $bytes.Length - 10; $length = 1 }
        }
        [BitConverter]::GetBytes([int]$length).CopyTo($bytes, $offset)
        [IO.File]::WriteAllBytes($ZipPath, $bytes)
    }
    return Get-SampleHash $files['SHA256SUMS.txt']
}

function Test-UpdateCase([string]$Case, [string]$Problem) {
    $work = Join-Path $fixture $Case
    [void][IO.Directory]::CreateDirectory($work)
    $next = Join-Path $work 'next'
    $payload = Join-Path $work 'payload.zip'
    $env:RUSTCAPX_UPDATE_KIND = if ($Case -in 'free', 'mixed-free', 'drop-windows') { 'unsigned' } else { 'signed' }
    $expected = New-UpdateSample $payload
    $bytes = [IO.File]::ReadAllBytes($payload)
    $signature = $testSigner.SignData($bytes)
    switch ($Case) {
        'wrong-key' {
            $wrong = [Security.Cryptography.ECDsaCng]::new(256)
            try { $signature = $wrong.SignData($bytes) } finally { $wrong.Dispose() }
        }
        'bad-sig' { $signature[0] = $signature[0] -bxor 1 }
        'short-sig' { $signature = [byte[]]::new(63) }
        'long-sig' { $signature = [byte[]]::new(65) }
        'changed-zip' {
            # Even a matching updated GitHub digest cannot replace the project signature.
            $bytes[100] = $bytes[100] -bxor 1
            [IO.File]::WriteAllBytes($payload, $bytes)
        }
    }
    if ($case -ne 'no-sig') { [IO.File]::WriteAllBytes((Join-Path $work 'payload.sig'), $signature) }
    $env:RUSTCAPX_UPDATE_WORK = $work
    $env:RUSTCAPX_UPDATE_CURRENT = $current
    $env:RUSTCAPX_UPDATE_VERSION = '0.2.10'
    $env:RUSTCAPX_UPDATE_SHA256 = Get-SampleHash ([IO.File]::ReadAllBytes($payload))
    switch ($Case) {
        'tiny' { [IO.File]::WriteAllBytes($payload, [byte[]](1, 2, 3)) }
        'wrong-digest' { $env:RUSTCAPX_UPDATE_SHA256 = '0' * 64 }
        'bad-digest' { $env:RUSTCAPX_UPDATE_SHA256 = 'A' * 64 }
        'older' { $env:RUSTCAPX_UPDATE_VERSION = '0.2.8' }
        'same' { $env:RUSTCAPX_UPDATE_VERSION = '0.2.9' }
        'noncanonical' { $env:RUSTCAPX_UPDATE_VERSION = '0.2.010' }
        'overflow' { $env:RUSTCAPX_UPDATE_VERSION = '0.2.65536' }
        'bad-kind' { $env:RUSTCAPX_UPDATE_KIND = 'other' }
        'relative' { $env:RUSTCAPX_UPDATE_CURRENT = 'rustcapx.exe' }
        'existing' { [void][IO.Directory]::CreateDirectory($next) }
    }
    $calls = [Collections.Generic.List[string]]::new()
    $output = [Collections.Generic.List[string]]::new()
    $reason = ''
    try { Confirm-RustCapXUpdate | ForEach-Object { $output.Add($_) } }
    catch { $reason = $_.Exception.Message }
    if ($Problem) {
        if (!$reason -or !$reason.Contains($Problem) -or $output.Count) {
            throw ('{0} expected rejection [{1}], got [{2}] and {3} output lines' -f $Case, $Problem, $reason, $output.Count)
        }
        if ($case -in 'bad-sig', 'wrong-key', 'short-sig', 'long-sig', 'no-sig', 'changed-zip' -and
            [IO.Directory]::Exists($next)) { throw 'Unverified ZIP was extracted' }
        if ($Case -ceq 'administrator' -and $calls.Count) { throw 'Elevated verifier reached signer' }
    } else {
        if ($reason -or $output.Count -ne 1 -or $output[0] -cne $expected) {
            throw ('{0} expected one matching manifest digest, got [{1}] and {2} output lines' -f $Case, $reason, $output.Count)
        }
        $checked = @($current)
        if ($case -notin 'free', 'opt-in-windows') { $checked += 'chain' }
        foreach ($exe in 'rustcapx.exe', 'rustcapx-cli.exe', 'rustcapx-mcp.exe') {
            $checked += Join-Path $next $exe
            if ($case -ceq 'opt-in-windows' -and $exe -ceq 'rustcapx.exe') { $checked += 'chain' }
        }
        if (($calls -join '|') -cne ($checked -join '|') -or [IO.Directory]::GetFiles($next).Length -ne 15) {
            throw 'Unexpected publisher checks or staged contents'
        }
    }
    if ([IO.File]::ReadAllText($current) -cne 'installed' -or [IO.File]::Exists((Join-Path $work 'LICENSE'))) {
        throw 'An existing file changed or a file escaped staging'
    }
}

# Independent ordinal list of the fourteen files covered by SHA256SUMS.txt.
$sorted = @('BUILD-INFO.txt', 'Cargo.lock', 'DEPENDENCIES.tsv', 'DEVELOPER_KIT.md',
    'LICENSE', 'PACKAGING.md', 'README.md', 'RUST-STD-COPYRIGHT.html', 'SOURCE_BUNDLE.md',
    'THIRD-PARTY-LICENSES.txt', 'WINDOWS_VALIDATION.md', 'rustcapx-cli.exe', 'rustcapx-mcp.exe', 'rustcapx.exe')
$cases = [ordered]@{
    valid = ''; unix = ''; free = ''; 'opt-in-windows' = ''
    'bad-kind' = 'signing mode'; 'drop-windows' = 'embedded signature'; 'mixed-free' = 'embedded signature'
    'bad-sig' = 'project signature'; 'wrong-key' = 'project signature'; 'no-sig' = 'payload.sig'
    'short-sig' = 'project signature size'; 'long-sig' = 'project signature size'; 'changed-zip' = 'project signature'
    administrator = 'non-elevated'; relative = 'local absolute'; existing = 'Staging folder exists'
    'unsigned-installed' = 'embedded signature'; 'untrusted-installed' = 'embedded signature'
    'untimed-installed' = 'embedded signature'; 'invalid-chain' = 'Untrusted code signing'
    'wrong-digest' = 'Release digest'; 'bad-digest' = 'Invalid update'
    older = 'newer version'; same = 'newer version'; noncanonical = 'Invalid update'
    overflow = 'version component'; 'wrong-root' = 'Missing package file'
    traversal = 'Missing package file'; 'case-change' = 'Missing package file'
    subfolder = 'Missing package file'; duplicate = 'Duplicate ZIP entry'; missing = 'Unexpected ZIP directory'
    tiny = 'Unexpected ZIP size'; 'mixed-release' = 'program or version'
    extra = 'Unexpected ZIP directory'; link = 'ZIP entry size or type'; empty = 'ZIP entry size or type'
    oversized = 'ZIP entry size or type'; shorter = 'Extra decompressed data'; longer = 'Truncated ZIP entry'
    'bad-bounds' = 'ZIP bounds'; 'huge-info' = 'Oversized metadata'
    edited = 'Package checksum'; partial = 'Package checksum'; 'extra-line' = 'Package checksum'
    'duplicate-publisher' = 'package identity'; publisher = 'package identity'; 'unsigned-title' = 'package identity'
    unsigned = 'embedded signature'; catalog = 'embedded signature'; untimed = 'embedded signature'
    'different-cert' = 'Publisher certificate'; 'different-thumbprint' = 'Publisher certificate'
    product = 'program or version'; filename = 'program or version'; 'version-text' = 'program or version'
    'version-number' = 'program or version'; revision = 'program or version'
}
$target = [IO.Path]::Combine($root, 'target')
[void][IO.Directory]::CreateDirectory($target)
$target = Get-UpdatePath $target $true
$fixture = [IO.Path]::Combine($target, ('update-test-' + [guid]::NewGuid().ToString('N')))
[void](New-Item -ItemType Directory -Path $fixture)
$previous = @{}
try {
    foreach ($key in 'CURRENT', 'WORK', 'VERSION', 'SHA256', 'KIND') {
        $name = 'RUSTCAPX_UPDATE_' + $key
        $previous[$name] = [Environment]::GetEnvironmentVariable($name)
    }
    $installed = [IO.Path]::Combine($fixture, 'installed [sample]')
    [void][IO.Directory]::CreateDirectory($installed)
    $current = [IO.Path]::Combine($installed, 'rustcapx.exe')
    [IO.File]::WriteAllText($current, 'installed')
    foreach ($pair in $cases.GetEnumerator()) { Test-UpdateCase $pair.Key $pair.Value }
    Write-Output ('Passed {0} offline RustCapX update checks' -f $cases.Count)
} finally {
    $testSigner.Dispose()
    foreach ($name in $previous.Keys) { [Environment]::SetEnvironmentVariable($name, $previous[$name]) }
    $resolved = Get-UpdatePath $fixture $true
    if ([IO.Path]::GetDirectoryName($resolved) -ceq $target -and
        [IO.Path]::GetFileName($resolved) -cmatch '\Aupdate-test-[a-f0-9]{32}\z') {
        Remove-Item -LiteralPath $resolved -Recurse -Force
    }
}
