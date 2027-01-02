#requires -Version 5.1
# Feed synthetic HttpResponseMessages to a fake client. No HTTP requests or credentials.
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
. (Join-Path $root 'rust\src\desktop\updates\fetch.ps1')

function New-TestReply([int]$Status, [byte[]]$Bytes = @(), [string]$Location, [int]$Length = -1) {
    $reply = [Net.Http.HttpResponseMessage]::new([Enum]::ToObject([Net.HttpStatusCode], $Status))
    if ($Location) { $reply.Headers.Location = [Uri]::new($Location, [UriKind]::RelativeOrAbsolute) }
    $reply.Content = [Net.Http.ByteArrayContent]::new($Bytes)
    if ($Length -ge 0) { $reply.Content.Headers.ContentLength = $Length }
    return $reply
}

$api = 'https://api.github.com/repos/soyjxck/rustcapx/releases?per_page=30'
$zip = 'https://github.com/soyjxck/rustcapx/releases/download/v1.2.3/rustcapx-1.2.3-x64-signed-preview.zip'
$portable = $zip.Replace('signed-', 'unsigned-')
$sig = $portable + '.sig'
$cdn = 'https://release-assets.githubusercontent.com/example.zip?key=example&more=1'
$objects = 'https://objects.githubusercontent.com/object'
$work = [IO.Path]::Combine($root, 'target', 'test-update-fetch-' + [guid]::NewGuid().ToString('N'))
$feedPath = [IO.Path]::Combine($work, 'feed.json')
$zipPath = [IO.Path]::Combine($work, 'payload.zip')
$sigPath = [IO.Path]::Combine($work, 'payload.sig')
$link = [IO.Path]::Combine($work, 'link')

function Assert-Fetch([int]$Expected, [object[]]$Replies, [string]$Url = $api,
                      [string]$Size = '3', [string]$Directory = $work) {
    $client = [pscustomobject]@{ Pending = [Collections.Queue]::new(); Requests = 0; NextUrl = $Url }
    foreach ($reply in $Replies) { $client.Pending.Enqueue($reply) }
    $client | Add-Member ScriptMethod GetAsync {
        param($Uri, $Option)
        $this.Requests++
        if ($Option -ne [Net.Http.HttpCompletionOption]::ResponseHeadersRead) { throw 'Buffered HTTP mode' }
        if ($Uri.OriginalString -cne $this.NextUrl) { throw 'Unexpected request' }
        $item = $this.Pending.Dequeue()
        if ($item.Headers.Location) { $this.NextUrl = $item.Headers.Location.OriginalString }
        $task = [Threading.Tasks.TaskCompletionSource[Net.Http.HttpResponseMessage]]::new()
        $task.SetResult($item)
        return $task.Task
    }
    try { $actual = Invoke-RustCapXFetch $client $Directory $Url $Size }
    catch {
        if ($Expected -ne 1) { throw }
        $actual = 1
    }
    if ($actual -ne $Expected -or $client.Requests -ne $Replies.Count -or $client.Pending.Count) {
        throw ('Expected status {0} for {1} request(s), got {2} for {3}' -f $Expected, $Replies.Count, $actual, $client.Requests)
    }
}

$handler = New-RustCapXHttpHandler
try {
    if ($handler.AllowAutoRedirect -or $handler.UseCookies -or $handler.UseDefaultCredentials -or
        $handler.UseProxy -or $null -ne $handler.Credentials) { throw 'Unexpected HTTP handler defaults' }
} finally { $handler.Dispose() }

[void][IO.Directory]::CreateDirectory($work)
try {
    # The old feed and old package names must never be accepted after a rename.
    Assert-Fetch 1 @() ($api.Replace('/rustcapx/', '/rustcap/'))
    Assert-Fetch 1 @() ($zip.Replace('/rustcapx/', '/rustcap/'))
    Assert-Fetch 1 @() ($zip.Replace('/rustcapx-', '/rustcap-'))
    foreach ($bad in ($api + '&extra=1'), $zip.Replace('v1.', 'v2.'), $zip.Replace('1.2.3', '01.2.3'),
        $zip.Replace('1.2.3', '1.2.65536'), $zip.Replace('https:', 'http:'),
        $zip.Replace('signed-', 'other-'), ($zip + '?other')) {
        Assert-Fetch 1 @() $bad
    }
    foreach ($bad in ($sig + '.sig'), $sig.Replace('v1.', 'v2.'), $sig.Replace('.zip.sig', '.sig'),
        $sig.Replace('.sig', '.SIG'), ($sig + '?other'), $sig.Replace('unsigned', 'ununsigned')) {
        Assert-Fetch 1 @() $bad '64'
    }
    foreach ($size in '', '0', '63', '064', '65', '67108864') { Assert-Fetch 1 @() $sig $size }
    foreach ($size in '', '0', '03', '-2', '3e0', '67108865') { Assert-Fetch 1 @() $zip $size }
    Assert-Fetch 1 @() -Directory 'relative'
    Assert-Fetch 1 @() -Directory '\\unavailable\share'
    # Windows puts TEMP in 8.3 form for account names that are long or contain a space.
    $short = $env:SystemDrive + '\PROGRA~1'
    if ([IO.Directory]::Exists($short)) {
        Assert-Fetch 44 (New-TestReply 404) -Directory $short
        Assert-Fetch 1 @() -Directory ($short + '\..\Windows')
        Assert-Fetch 1 @() -Directory ($short + '.')
    } else { Write-Warning 'This drive has no 8.3 names. Short paths were not tested.' }
    [void](New-Item -ItemType Junction -Path $link -Value $root)
    foreach ($bad in $link, ($link + '\rust'), ($work + '\.'), ($work + '\..\..\rust'), ($work + '\nul'), ($work + '\missing')) {
        Assert-Fetch 1 @() -Directory $bad
    }
    Assert-Fetch 44 (New-TestReply 404) -Directory ($work + '\')
    Assert-Fetch 44 (New-TestReply 404)
    Assert-Fetch 44 (New-TestReply 404) $zip
    Assert-Fetch 44 (New-TestReply 404) ($zip + '.sig') '64'
    Assert-Fetch 44 (New-TestReply 404) $portable
    Assert-Fetch 43 (New-TestReply 403)
    Assert-Fetch 43 (New-TestReply 429)
    Assert-Fetch 1 (New-TestReply 500)
    Assert-Fetch 1 (New-TestReply 206) $zip
    Assert-Fetch 1 (New-TestReply 302 -Location $cdn)
    foreach ($bad in '/relative', 'https://github.com/foo', 'https://objects.githubusercontent.com.example.com/a',
        'https://user@objects.githubusercontent.com/a', 'https://objects.githubusercontent.com:8080/a',
        'http://objects.githubusercontent.com/a', ($cdn + '#fragment')) {
        Assert-Fetch 1 (New-TestReply 302 -Location $bad) $zip
        Assert-Fetch 1 (New-TestReply 302 -Location $bad) $sig '64'
    }
    Assert-Fetch 1 @((New-TestReply 302 -Location $cdn), (New-TestReply 307 -Location $objects),
                     (New-TestReply 302 -Location $cdn)) $zip
    Assert-Fetch 1 (New-TestReply 200)
    Assert-Fetch 1 (New-TestReply 200 -Length (3MB + 1))
    Assert-Fetch 1 (New-TestReply 200 ([byte[]]::new(3MB + 1)) -Length 3MB)
    Assert-Fetch 1 (New-TestReply 200 @(1,2) -Length 3) $zip
    Assert-Fetch 1 (New-TestReply 200 @(1,2,3,4) -Length 3) $zip
    foreach ($length in 63, 65) {
        $body = [byte[]]::new($length)
        Assert-Fetch 1 (New-TestReply 200 $body) $sig '64'
        Assert-Fetch 1 (New-TestReply 200 $body -Length 64) $sig '64'
    }
    if ([IO.File]::Exists($feedPath) -or [IO.File]::Exists($zipPath) -or [IO.File]::Exists($sigPath)) {
        throw 'Partial download remained'
    }

    Assert-Fetch 0 (New-TestReply 200 @(91,93))
    Assert-Fetch 1 (New-TestReply 200 @(65))
    if ([IO.File]::ReadAllText($feedPath) -cne '[]') { throw 'Feed was overwritten' }
    Assert-Fetch 0 @((New-TestReply 302 -Location $cdn), (New-TestReply 307 -Location $objects),
                     (New-TestReply 200 @(0,1,255))) $portable
    $signature = [byte[]](192..255)
    Assert-Fetch 0 @((New-TestReply 302 -Location $cdn), (New-TestReply 200 $signature)) $sig '64'
    Assert-Fetch 1 (New-TestReply 200 ([byte[]]::new(64))) ($zip + '.sig') '64'
    if (([IO.File]::ReadAllBytes($sigPath) -join ',') -ne ($signature -join ',')) { throw 'Signature data changed' }
    Assert-Fetch 1 (New-TestReply 200 @(65,66,67)) $zip
    if (([IO.File]::ReadAllBytes($zipPath) -join ',') -ne '0,1,255') { throw 'ZIP data changed' }

    $pending = [Threading.Tasks.TaskCompletionSource[int]]::new()
    $timedOut = $false
    try { Wait-RustCapXRead $pending.Task 5 }
    catch { $timedOut = $_.Exception.Message -eq 'Download timed out' }
    if (!$timedOut) { throw 'Unbounded read' }

    # A download that keeps receiving data must not end early, even at 32 kbit/s.
    foreach ($case in @(3145728, $api, ''), @(8073446, $zip, '8073446'), @(64MB, $portable, '67108864')) {
        $longest = 0
        & {
            $read = ${function:Wait-RustCapXRead}
            function Wait-RustCapXRead($Task, [int]$Remaining) {
                $script:longest = [Math]::Max($script:longest, $Remaining)
                & $read $Task $Remaining
            }
            Assert-Fetch 44 (New-TestReply 404) $case[1] $case[2]
        }
        if ($longest -lt $case[0] / 4) { throw ('Only {0} ms for {1} bytes' -f $longest, $case[0]) }
    }
    Write-Output 'RustCapX offline update download tests passed.'
} finally {
    if ([IO.Directory]::Exists($link)) { [IO.Directory]::Delete($link) }
    [IO.File]::Delete($feedPath)
    [IO.File]::Delete($zipPath)
    [IO.File]::Delete($sigPath)
    [IO.Directory]::Delete($work)
}
