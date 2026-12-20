# This file is dot-sourced by the runner and its tests.
if (-not ('Zero.Bench.Native' -as [type])) {
    Add-Type -Path (Join-Path $PSScriptRoot 'Counters.cs')
}

function Get-ZeroQuantile([double[]] $Values, [double] $Q = 0.95) {
    if (!$Values.Length -or $Q -le 0 -or $Q -gt 1) { throw 'Invalid quantile input' }
    $sorted = @($Values | Sort-Object)
    $sorted[[int][math]::Ceiling($Q * $sorted.Count) - 1]
}

function Get-ZeroInventory([int] $RootId, [string] $Profile, [object[]] $Snapshot) {
    # Include the dedicated WebView2 browser even if it has been reparented.
    $rows = @{}
    $scope = @{}
    foreach ($p in $Snapshot) {
        $id = [int]$p.ProcessId
        $rows[$id] = $p
        if ($p.Name -eq 'msedgewebview2.exe' -and $p.CommandLine -and
            $p.CommandLine.IndexOf($Profile, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
            $scope[$id] = 'ui'
        }
    }
    if (!$rows.ContainsKey($RootId)) { throw 'Missing benchmark host' }
    $scope[$RootId] = 'host'
    do {
        $changed = $false
        foreach ($id in $rows.Keys) {
            if ($scope.ContainsKey($id)) { continue }
            $row = $rows[$id]
            $parentId = [int]$row.ParentProcessId
            if (!$scope.ContainsKey($parentId) -or $row.CreationDate -lt $rows[$parentId].CreationDate) { continue }
            $group = $scope[$parentId]
            if ($row.Name -match '^git(?:-.+)?\.exe$') { $group = 'git' }
            elseif ($row.Name -match '^codex(?:-.+)?\.exe$') { $group = 'codex' }
            elseif ($row.Name -match '^(chrome|msedge|firefox)\.exe$') { $group = 'preview' }
            elseif ($row.Name -eq 'msedgewebview2.exe' -and $group -eq 'host') {
                throw 'A WebView2 child lacks the dedicated profile. Cannot attribute rendering costs.'
            }
            $scope[$id] = $group
            $changed = $true
        }
    } while ($changed)

    foreach ($id in $scope.Keys) {
        $row = $rows[$id]
        $role = $row.Name
        if ($row.Name -eq 'msedgewebview2.exe') {
            if (!$row.CommandLine) { throw "Unable to classify WebView2 PID $id" }
            $role = if ($row.CommandLine -match '--type=([\w-]+)') { $Matches[1] } else { 'browser' }
        }
        # Never serialize command lines, which could contain project paths or credentials.
        [pscustomobject]@{
            id = $id
            parent = [int]$row.ParentProcessId
            born = $row.CreationDate.ToUniversalTime().Ticks
            group = $scope[$id]
            role = $role
            cpuTicks = [long]$row.UserModeTime + [long]$row.KernelModeTime
        }
    }
}

function Assert-ZeroInventory([object[]] $Inventory, [string] $State, [bool] $Visible) {
    $roles = @($Inventory | Where-Object group -eq 'ui' | ForEach-Object role)
    if ($State -in 'A','tray') {
        if ($Visible -or $roles.Count) { throw "Expected $State without a visible window or live UI process group" }
    } elseif (!$Visible -or $roles -notcontains 'browser' -or $roles -notcontains 'renderer') {
        throw 'Visible sample needs a non-minimized window, browser and renderer'
    }
    if ($State -ne 'D' -and $Inventory.group -contains 'codex') {
        throw "Unexpected Codex activity in $State"
    }
    if ($Inventory.group -contains 'preview') { throw 'Close the preview before measuring idle memory' }
}

function Get-ZeroSample($Process, [string] $Profile, [string] $State) {
    $fields = 'ProcessId,ParentProcessId,CreationDate,Name,CommandLine,UserModeTime,KernelModeTime'
    $snapshot = Get-CimInstance -Query "SELECT $fields FROM Win32_Process"
    $inventory = @(Get-ZeroInventory $Process.Id $Profile $snapshot)
    Assert-ZeroInventory $inventory $State ([Zero.Bench.Native]::Visible($Process))
    $total = @{ host = 0L; ui = 0L; codex = 0L; git = 0L; preview = 0L }
    foreach ($item in $inventory) {
        $counter = [Zero.Bench.Native]::Read($item.id)
        $privateBytes = $counter.PrivateWorkingSetSize.ToUInt64()
        $item | Add-Member NoteProperty privateBytes $privateBytes
        $item | Add-Member NoteProperty commitBytes $counter.PrivateUsage.ToUInt64()
        $item | Add-Member NoteProperty workingSetBytes $counter.WorkingSetSize.ToUInt64()
        $total[$item.group] += $privateBytes
    }
    [pscustomobject]@{
        utc = [datetime]::UtcNow.ToString('o')
        processCount = $inventory.Count
        privateMB = ($total.host + $total.ui)/1e6
        combinedMB = ($total.host + $total.ui + $total.codex + $total.git + $total.preview)/1e6
        groupsBytes = $total
        processes = $inventory
    }
}

function Measure-ZeroIdle($Process, [string] $Profile, [string] $State, [string] $Directory, [int] $Seconds) {
    $path = Join-Path $Directory "$State.jsonl"
    $samples = [Collections.Generic.List[object]]::new()
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $cpu = 0L
    $prior = @{}
    $late = 0
    $offset = 0L
    # Baseline CPU at t=0, then one memory observation and one CPU delta per second.
    for ($i = 0; $i -le $Seconds; $i++) {
        $remaining = 1000 * $i + $offset - $clock.ElapsedMilliseconds
        if ($remaining -gt 0) { [Threading.Thread]::Sleep([int]$remaining) }
        # Preserve diagnostic evidence after a host stall. Never use a delayed
        # run to certify a gate or try to catch up with back-to-back samples.
        if ($remaining -lt -1000) {
            $late++
            $offset -= $remaining
        }
        try {
            $sample = Get-ZeroSample $Process $Profile $State
        } catch {
            # WebView2 can replace a GPU process between inventory and sampling.
            # Only retry an exited PID. Rebuild the entire inventory, never skip a row.
            if ($_.Exception.Message -notmatch 'Unable to classify WebView2 PID (\d+)$') { throw }
            if (Get-Process -Id ([int]$Matches[1]) -ErrorAction SilentlyContinue) { throw }
            $sample = Get-ZeroSample $Process $Profile $State
        }
        $now = $clock.Elapsed.TotalSeconds
        if ($i -eq 0) { $start = $now }
        foreach ($p in $sample.processes) {
            if ($p.group -notin 'ui','host') { continue }
            $key = "$($p.id)/$($p.born)"
            if ($i -gt 0) { $cpu += $p.cpuTicks - [long]$prior[$key] }
            $prior[$key] = $p.cpuTicks
        }
        $sample | Add-Member NoteProperty elapsedSeconds $now
        $sample | ConvertTo-Json -Compress -Depth 6 | Add-Content -LiteralPath $path -Encoding utf8
        if ($i -gt 0) { $samples.Add($sample) }
    }
    $p95 = Get-ZeroQuantile $samples.privateMB
    $cpuPct = 100 * $cpu / 1e7 / ($now - $start) / [Environment]::ProcessorCount
    $limit = if ($State -eq 'tray') { 20 } else { 80 }
    [pscustomobject]@{
        state = $State
        lateSamples = $late
        seconds = $now - $start
        medianMB = Get-ZeroQuantile $samples.privateMB 0.5
        p95MB = $p95
        peakCombinedMB = Get-ZeroQuantile $samples.combinedMB 1
        meanCpuPercent = $cpuPct
        withinLimits = $late -eq 0 -and $p95 -lt $limit -and $cpuPct -lt 0.1
    }
}
