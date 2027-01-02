# Embedded in RustCapX. The parent supplies data in the environment and bounds the process lifetime.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
[void][Reflection.Assembly]::Load('System.Net.Http, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b03f5f7f11d50a3a')

function New-RustCapXHttpHandler {
    $handler = [Net.Http.HttpClientHandler]::new()
    $handler.AllowAutoRedirect = $false
    $handler.UseCookies = $false
    $handler.UseDefaultCredentials = $false
    $handler.UseProxy = $false
    return $handler
}

function Wait-RustCapXRead($Task, [int]$Remaining) {
    # ResponseHeadersRead ends HttpClient.Timeout at the headers. Bound every read too.
    if ($Remaining -le 0 -or !$Task.Wait([Math]::Min(12000, $Remaining))) { throw 'Download timed out' }
    return $Task.GetAwaiter().GetResult()
}

function Invoke-RustCapXFetch($Client, [string]$Work, [string]$Url, [string]$SizeText) {
    $feed = $Url.Equals('https://api.github.com/repos/soyjxck/rustcapx/releases?per_page=30')
    if ($feed) {
        $file = 'feed.json'
        $limit = 3MB
    } else {
        $part = '(?:0|[1-9][0-9]{0,4})'
        $pattern = '\Ahttps://github\.com/soyjxck/rustcapx/releases/download/v(?<version>' +
            $part + '\.' + $part + '\.' + $part + ')/rustcapx-\k<version>-x64-(?:un)?signed-preview\.zip(?:\.sig)?\z'
        if ($Url -cnotmatch $pattern) { throw 'Unexpected release URL' }
        foreach ($number in $Matches['version'].Split('.')) {
            if ([int]$number -gt 65535) { throw 'Invalid version component' }
        }
        if ($SizeText -cnotmatch '\A[1-9][0-9]{0,7}\z' -or [int]$SizeText -gt 64MB) {
            throw 'Invalid release size'
        }
        $limit = [int]$SizeText
        if ($Url.EndsWith('.sig', [StringComparison]::Ordinal)) {
            if ($limit -ne 64) { throw 'Invalid signature size' }
            $file = 'payload.sig'
        } else {
            $file = 'payload.zip'
        }
    }
    # Wait-RustCapXRead ends a download that stalls. One that keeps receiving data may be as
    # slow as 4 KB/s. Job::time_limit in windows.rs has to stay above this.
    $timeout = 20000 + [int]($limit / 4)

    # Windows can give TEMP with 8.3 names, such as RUNNER~1. Expand them and check
    # the folder they stand for. Any other shorthand is refused, before and after that.
    $Work = $Work.Replace('/', '\')
    $written = '\A[A-Za-z]:(?:\\[^:\\]*[^:\\. ])+\\?\z'
    if ($Work -cmatch $written) { $Work = [IO.Path]::GetFullPath($Work) }
    if ($Work -cnotmatch $written -or
        [IO.DriveInfo]::new($Work.Substring(0, 3)).DriveType -notin 'Fixed', 'Removable', 'Ram') {
        throw [IO.DirectoryNotFoundException]::new('Expected a local download directory')
    }
    for ($dir = [IO.DirectoryInfo]::new($Work); $null -ne $dir; $dir = $dir.Parent) {
        if (!$dir.Exists -or ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw [IO.DirectoryNotFoundException]::new('Missing or redirected directory')
        }
    }
    $path = [IO.Path]::Combine($Work, $file)
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $uri = [Uri]$Url
    for ($hop = 0; $hop -le 2; $hop++) {
        $request = $Client.GetAsync($uri, [Net.Http.HttpCompletionOption]::ResponseHeadersRead)
        $response = Wait-RustCapXRead $request ($timeout - $clock.ElapsedMilliseconds)
        try {
            $status = [int]$response.StatusCode
            if ($status -eq 404) { return 44 }
            if ($feed -and $status -in 403, 429) { return 43 }
            if ($status -in 301, 302, 303, 307, 308) {
                $uri = $response.Headers.Location
                if ($feed -or $hop -eq 2 -or !$uri -or !$uri.IsAbsoluteUri -or
                    $uri.OriginalString -cnotmatch '\Ahttps://(?:release-assets|objects)\.githubusercontent\.com/[^#\s\\]+\z') {
                    throw 'Unexpected redirect'
                }
                continue
            }
            if ($status -ne 200) { throw 'Unexpected HTTP response' }

            $length = $response.Content.Headers.ContentLength
            if ($null -ne $length -and ($length -lt 1 -or $length -gt $limit -or (!$feed -and $length -ne $limit))) {
                throw 'Unexpected Content-Length'
            }
            $stream = Wait-RustCapXRead ($response.Content.ReadAsStreamAsync()) ($timeout - $clock.ElapsedMilliseconds)
            $output = [IO.File]::Open($path, 'CreateNew', 'Write', 'None')
            $complete = $false
            try {
                $buffer = [byte[]]::new(64KB)
                $total = 0
                do {
                    $task = $stream.ReadAsync($buffer, 0, [Math]::Min($buffer.Length, $limit - $total + 1))
                    $count = Wait-RustCapXRead $task ($timeout - $clock.ElapsedMilliseconds)
                    $total += $count
                    if ($total -gt $limit) { throw 'Download too large' }
                    $output.Write($buffer, 0, $count)
                } while ($count)
                if (!$total -or (!$feed -and $total -ne $limit) -or ($null -ne $length -and $total -ne $length)) {
                    throw 'Incomplete download'
                }
                $complete = $true
            } finally {
                $output.Dispose()
                if (!$complete) { [IO.File]::Delete($path) }
            }
            return 0
        } finally { $response.Dispose() }
    }
}

# Dot-sourcing lets the offline tests supply a client that cannot access the network.
if ($MyInvocation.InvocationName -ne '.') {
    try {
        $client = [Net.Http.HttpClient]::new((New-RustCapXHttpHandler))
        try {
            $client.DefaultRequestHeaders.UserAgent.ParseAdd('RustCapX')
            $client.Timeout = [TimeSpan]::FromSeconds(12)
            $code = Invoke-RustCapXFetch $client $env:RUSTCAPX_UPDATE_WORK $env:RUSTCAPX_UPDATE_URL $env:RUSTCAPX_UPDATE_SIZE
        } finally { $client.Dispose() }
        exit $code
    } catch [IO.DirectoryNotFoundException] {
        exit 45
    } catch {
        # Errors can include private, short-lived GitHub storage URLs.
        exit 1
    }
}
