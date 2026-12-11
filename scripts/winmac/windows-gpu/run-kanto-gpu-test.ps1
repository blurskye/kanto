[CmdletBinding()]
param(
    [switch]$Software,
    [string]$OutputDirectory
)

$ErrorActionPreference = 'Stop'
$sessionId = (Get-Process -Id $PID).SessionId
$desktop = [Environment]::GetFolderPath([Environment+SpecialFolder]::DesktopDirectory)
if (-not $OutputDirectory) {
    $stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
    $OutputDirectory = Join-Path $desktop "Kanto-GPU-$stamp"
}
$OutputDirectory = [IO.Path]::GetFullPath($OutputDirectory)
$archive = Join-Path $OutputDirectory 'kanto-gpu-results.zip'
$summaryFile = Join-Path $OutputDirectory 'kanto-gpu-summary.md'
if (Test-Path -LiteralPath $archive) { throw "Results already exist: $archive" }
New-Item -ItemType Directory -Path $OutputDirectory -Force | Out-Null
$work = Join-Path ([IO.Path]::GetTempPath()) ('kanto-gpu-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null

$python = Join-Path $PSScriptRoot 'python\python.exe'
$observer = Join-Path $PSScriptRoot 'tools\observe.py'
$fixture = Join-Path $PSScriptRoot 'tools\native-playback-loop.webm'
$package = Join-Path $PSScriptRoot 'package'
$app = Join-Path $PSScriptRoot 'desktop\kanto-desktop-native.exe'
$code = 1
try {
    $video = @(Get-CimInstance Win32_VideoController |
        Select-Object Name, AdapterCompatibility, DriverVersion, PNPDeviceID, Status, CurrentHorizontalResolution, CurrentVerticalResolution)
    $video | Format-Table -AutoSize | Out-String | Write-Host
    $video | ConvertTo-Json -Depth 3 | Set-Content -Encoding UTF8 (Join-Path $work 'display-adapters.json')
    $mode = if ($Software) { 'software dry-run' } else { 'GPU acceptance' }
    "Windows desktop session: $sessionId; mode: $mode" | Tee-Object -FilePath (Join-Path $work 'session.txt')
    if ($sessionId -eq 0 -or -not [Environment]::UserInteractive) {
        throw 'Run on an unlocked interactive Windows desktop, not in Session 0.'
    }
    if (-not $Software -and -not ($video | Where-Object {
        $_.Status -eq 'OK' -and ($_.Name -match 'NVIDIA|AMD|Radeon' -or $_.PNPDeviceID -match 'VEN_(10DE|1002)')
    })) {
        throw 'No working NVIDIA or AMD driver was found. GPUI also verifies the adapter it actually draws on.'
    }
    foreach ($file in @($python, $observer, $fixture, $app, (Join-Path $package 'kanto-daemon.exe'))) {
        if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { throw "Missing kit file: $file" }
    }
    $stdout = Join-Path $work 'observer.log'
    $stderr = Join-Path $work 'observer-errors.log'
    $arguments = @('-I', '-B', '-u') + @($observer, $package, $app, $fixture, $work | ForEach-Object { '"' + $_ + '"' })
    if ($Software) { $arguments += '--software' }
    $process = Start-Process -FilePath $python -ArgumentList $arguments -WorkingDirectory $PSScriptRoot `
        -NoNewWindow -RedirectStandardOutput $stdout -RedirectStandardError $stderr -PassThru
    if (-not $process.WaitForExit(18 * 60 * 1000)) {
        & taskkill.exe /T /F /PID $process.Id | Out-Null
        throw 'The observer exceeded 18 minutes. Partial results are included.'
    }
    $code = $process.ExitCode
    if ($code -ne 0) { Get-Content -LiteralPath $stderr -Tail 20 | Write-Host }
} catch {
    $_ | Out-String | Set-Content -Encoding UTF8 (Join-Path $work 'launcher-error.txt')
    Write-Warning $_.Exception.Message
} finally {
    $summary = Join-Path $work 'summary.md'
    if (-not (Test-Path -LiteralPath $summary)) {
        $reason = if (Test-Path -LiteralPath (Join-Path $work 'launcher-error.txt')) {
            Get-Content -LiteralPath (Join-Path $work 'launcher-error.txt') -Raw
        } else {
            'The observer exited before writing a summary. See the logs in the results ZIP.'
        }
        "# Kanto Windows GPU playback`r`n`r`nAcceptance: FAIL`r`n`r`n$reason" |
            Set-Content -Encoding UTF8 $summary
        $code = 1
    }
    Copy-Item -LiteralPath $summary -Destination $summaryFile
    Compress-Archive -Path (Join-Path $work '*') -DestinationPath $archive -CompressionLevel Fastest
    Get-Content -LiteralPath $summaryFile -Encoding UTF8 | Write-Host
    Write-Host "Results: $archive"
    Remove-Item -LiteralPath $work -Recurse -Force
}
exit $code
