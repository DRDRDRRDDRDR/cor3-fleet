$ErrorActionPreference = 'Stop'
$edge = @("${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe", "$env:ProgramFiles\Microsoft\Edge\Application\msedge.exe") |
    Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
if (!$edge) { throw 'Microsoft Edge not found' }
$fixture = [Uri]::new((Join-Path $PSScriptRoot 'fixture.html'))
if (!$fixture.IsFile -or $fixture.IsUnc) { throw 'Expected local file' }
$profile = Join-Path ([IO.Path]::GetTempPath()) ('fleet-edge-' + [guid]::NewGuid().ToString('N'))
$target = Join-Path (Split-Path $PSScriptRoot) 'target'
[IO.Directory]::CreateDirectory($target) | Out-Null
$prefix = Join-Path $target ('browser-smoke-' + (Get-Date -Format 'yyyyMMdd-HHmmss-fff'))
$options = @('--headless', '--dump-dom', '--no-first-run', '--no-default-browser-check', '--disable-sync',
    '--disable-background-networking', '--disable-extensions', '--host-resolver-rules="MAP * ~NOTFOUND"',
    '--window-size=1000,800', "--user-data-dir=`"$profile`"", $fixture.AbsoluteUri)
$result = 'FAIL'
"START $(Get-Date -Format o)`nEDGE $((Get-Item $edge).VersionInfo.ProductVersion) $options" | Set-Content "$prefix.log" -Encoding UTF8
try {
    New-Item -ItemType Directory -Path $profile | Out-Null
    $process = Start-Process -FilePath $edge -ArgumentList $options -Wait -PassThru -NoNewWindow `
        -RedirectStandardOutput "$prefix.html" -RedirectStandardError "$prefix.stderr.log"
    "EXIT $($process.ExitCode)" | Add-Content "$prefix.log" -Encoding UTF8
    $dom = [IO.File]::ReadAllText("$prefix.html")
    $report = [regex]::Match($dom, '(?s)<pre id="results">(.*?)</pre>').Groups[1].Value
    $report | Add-Content "$prefix.log" -Encoding UTF8
    if ($process.ExitCode -ne 0 -or $report -notmatch 'TOTAL ([1-9][0-9]*) FAILED 0$') { throw 'Edge smoke failed' }
    if ([regex]::Matches($report, '(?m)^PASS ').Count -ne [int]$Matches[1]) { throw 'Incomplete test output' }
    $result = 'PASS'
} finally {
    "END $(Get-Date -Format o)`n$result" | Add-Content "$prefix.log" -Encoding UTF8
    Write-Output "$prefix.log"
    Get-Content "$prefix.log" -Encoding UTF8
    if (Test-Path -LiteralPath $profile) { Remove-Item -LiteralPath $profile -Force -Recurse }
}
