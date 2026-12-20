[CmdletBinding()]
param(
    [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\zero.exe'),
    [ValidateSet('A','B','C','D')][string]$Mode = 'C',
    [ValidateRange(1,100)][int]$Trials = 5,
    [ValidateRange(0,600)][int]$SettleSeconds = 60,
    [ValidateRange(1,3600)][int]$SampleSeconds = 120,
    [ValidateRange(1,600)][int]$TimeoutSeconds = 60,
    [switch]$Tray,
    [switch]$StartupOnly,
    [switch]$ColdLaunch,
    [switch]$FailOnMiss,
    [string]$Installer,
    [string]$DataRoot = (Join-Path $env:LOCALAPPDATA 'ZeroBench')
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($Tray -and ($StartupOnly -or $Mode -in 'A','D')) { throw 'Tray requires mode B or C idle sampling' }
if ($ColdLaunch -and (!$StartupOnly -or $Trials -ne 1)) { throw 'Cold launch requires -StartupOnly -Trials 1' }
if (![Environment]::Is64BitProcess) { throw 'Run using 64-bit PowerShell' }
. (Join-Path $PSScriptRoot 'Sampler.ps1')
$Exe = (Resolve-Path -LiteralPath $Exe).ProviderPath
$base = [IO.Directory]::CreateDirectory((Join-Path $DataRoot $Mode)).FullName
$webview = Join-Path $base 'wv2'
$stamp = [datetime]::UtcNow.ToString('yyyyMMdd-HHmmss-fff')
$folder = Join-Path $base "$stamp-$PID"
$null = New-Item -ItemType Directory -Path $folder
Write-Host "Writing samples to $folder"

$machine = Get-CimInstance Win32_ComputerSystem
$os = Get-CimInstance Win32_OperatingSystem
$meta = [ordered]@{
    model = $machine.Model
    cpu = @(Get-CimInstance Win32_Processor | ForEach-Object Name)
    logicalProcessors = [Environment]::ProcessorCount
    ramBytes = $machine.TotalPhysicalMemory
    os = "$($os.Caption) $($os.BuildNumber)"
    boot = $os.LastBootUpTime.ToUniversalTime().ToString('o')
    graphics = @(Get-CimInstance Win32_VideoController | Select-Object Name,DriverVersion,CurrentRefreshRate,CurrentHorizontalResolution,CurrentVerticalResolution)
    power = powercfg.exe /getactivescheme
    exeSha256 = (Get-FileHash -LiteralPath $Exe -Algorithm SHA256).Hash
    exeVersion = (Get-Item -LiteralPath $Exe).VersionInfo.ProductVersion
    webviewVersion = $null
    mode = $Mode
    startupOnly = [bool]$StartupOnly
    coldLaunch = [bool]$ColdLaunch
    trials = $Trials
    settleSeconds = $SettleSeconds
    sampleSeconds = $SampleSeconds
    existingWebViewProfile = Test-Path -LiteralPath $webview
}
if (Get-Command git.exe -ErrorAction SilentlyContinue) {
    $meta.checkout = git.exe -C $PSScriptRoot rev-parse HEAD 2>$null
}
if (Get-Command codex.exe -ErrorAction SilentlyContinue) { $meta.codexVersion = codex.exe --version }
if ($Installer) {
    $package = Get-Item -LiteralPath $Installer
    $meta.installer = $package.Name
    $meta.installerMB = $package.Length / 1e6
}
$config = Join-Path $folder 'environment.json'
$meta | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $config -Encoding utf8

$runs = [Collections.Generic.List[object]]::new()
for ($trial = 1; $trial -le $Trials; $trial++) {
    # Keep the persistent WebView2/fixture profile. Each launch gets fresh markers.
    $work = (New-Item -ItemType Directory -Path (Join-Path $base "$stamp-$PID-$trial")).FullName
    $trialDir = (New-Item -ItemType Directory -Path (Join-Path $folder $trial)).FullName
    $readyMs = 0.0
    $child = [Zero.Bench.Native]::Start($Exe, $Mode, $work, $webview, [ref]$readyMs, $TimeoutSeconds)
    try {
        Write-Host ("Trial {0}/{1} ready in {2:F2} ms" -f $trial, $Trials, $readyMs)
        $run = [ordered]@{ trial = $trial; readyMs = $readyMs; pid = $child.Id }
        if ($Mode -in 'C','D') {
            # Fixture counts are computed after the first ready marker. Do not
            # charge this verification to startup or seed a normal app profile.
            $timer = [Diagnostics.Stopwatch]::StartNew()
            do {
                Start-Sleep -Milliseconds 50
                $counts = Get-Content -Raw -LiteralPath (Join-Path $work 'ready') | ConvertFrom-Json
                if ($timer.Elapsed.TotalSeconds -gt $TimeoutSeconds) { throw 'Missing fixture counts' }
            } until ($null -ne $counts.PSObject.Properties['messages'])
            if ($counts.projects -ne 20 -or $counts.threads -ne 1000 -or
                $counts.messages -ne 100000 -or $counts.longestThread -ne 10000) {
                throw 'Unexpected benchmark fixture size'
            }
        }
        if (!$StartupOnly) {
            Start-Sleep -Seconds $SettleSeconds
            if (!$meta.webviewVersion -and $Mode -ne 'A') {
                $snapshot = Get-ZeroSample $child $webview $Mode
                $browser = @($snapshot.processes | Where-Object role -eq 'browser')[0]
                $meta.webviewVersion = (Get-Process -Id $browser.id).MainModule.FileVersionInfo.ProductVersion
                $meta | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $config -Encoding utf8
            }
            $run.idle = Measure-ZeroIdle $child $webview $Mode $trialDir $SampleSeconds
            if ($Tray) {
                [IO.File]::WriteAllText((Join-Path $work 'tray'), '')
                $timer = [Diagnostics.Stopwatch]::StartNew()
                while (![IO.File]::Exists((Join-Path $work 'tray-ready'))) {
                    if ($child.HasExited -or $timer.Elapsed.TotalSeconds -gt $TimeoutSeconds) {
                        throw 'The tray transition did not finish'
                    }
                    Start-Sleep -Milliseconds 50
                }
                Start-Sleep -Seconds $SettleSeconds
                $run.tray = Measure-ZeroIdle $child $webview 'tray' $trialDir $SampleSeconds
            }
        }
        Copy-Item -LiteralPath (Join-Path $work 'ready') -Destination $trialDir
    } finally {
        if (!$child.HasExited) {
            [IO.File]::WriteAllText((Join-Path $work 'quit'), '')
            if (!$child.WaitForExit($TimeoutSeconds * 1000)) {
                throw "PID $($child.Id) did not acknowledge quit. Stop the benchmark instance before retrying."
            }
        }
        $exitCode = $child.ExitCode
        $child.Dispose()
    }
    if ($exitCode -ne 0) { throw "Benchmark app exited with code $exitCode" }
    $runs.Add([pscustomobject]$run)
    $run | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $trialDir 'run.json') -Encoding utf8
    if ($trial -lt $Trials) { Start-Sleep -Seconds 1 }
}

$summary = [ordered]@{
    mode = $Mode
    count = $Trials
    startupP95ms = Get-ZeroQuantile $runs.readyMs
    startupMaxMs = Get-ZeroQuantile $runs.readyMs 1
    results = $folder
}
$miss = $Installer -and $meta.installerMB -ge 25
if (!$StartupOnly) {
    $summary.worstP95MB = Get-ZeroQuantile @($runs | ForEach-Object { $_.idle.p95MB }) 1
    $summary.worstMeanCpuPercent = Get-ZeroQuantile @($runs | ForEach-Object { $_.idle.meanCpuPercent }) 1
    $summary.peakCombinedMB = Get-ZeroQuantile @($runs | ForEach-Object { $_.idle.peakCombinedMB }) 1
    $summary.lateSamples = ($runs | ForEach-Object { $_.idle.lateSamples; if ($Tray) { $_.tray.lateSamples } } | Measure-Object -Sum).Sum
    $summary.fullSampleWindow = $summary.lateSamples -eq 0 -and $Trials -ge 5 -and $SampleSeconds -ge 120 -and $SettleSeconds -ge 60
    $miss = $miss -or $summary.lateSamples -gt 0
    $miss = $miss -or $summary.worstP95MB -ge 80 -or $summary.worstMeanCpuPercent -ge 0.1
    if ($Tray) {
        $summary.trayWorstP95MB = Get-ZeroQuantile @($runs | ForEach-Object { $_.tray.p95MB }) 1
        $summary.trayWorstMeanCpuPercent = Get-ZeroQuantile @($runs | ForEach-Object { $_.tray.meanCpuPercent }) 1
        $miss = $miss -or $summary.trayWorstP95MB -ge 20 -or $summary.trayWorstMeanCpuPercent -ge 0.1
    }
} else {
    $limit = if ($ColdLaunch) { 800 } else { 300 }
    $miss = $miss -or $summary.startupP95ms -ge $limit
}
$summary.thresholdMiss = [bool]$miss
$summary | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $folder 'summary.json') -Encoding utf8
[pscustomobject]$summary
if ($FailOnMiss -and $miss) { throw 'Recorded measurements outside threshold. See summary.json.' }
