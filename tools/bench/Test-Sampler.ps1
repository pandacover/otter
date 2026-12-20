# No compiler toolchain or WebView2 deployment required. Windows PowerShell 5.1.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'Sampler.ps1')
if ((Get-ZeroQuantile (100..1)) -ne 95) { throw 'Nearest-rank p95 failed' }

function New-SampleRow($Id, $Parent, $Name, $Cmd = '') {
    [pscustomobject]@{
        ProcessId = $Id; ParentProcessId = $Parent; Name = $Name
        CreationDate = [datetime]::UtcNow; CommandLine = $Cmd; UserModeTime = 0; KernelModeTime = 0
    }
}
$rows = @(
    New-SampleRow 11 0 'zero.exe'
    New-SampleRow 12 0 'msedgewebview2.exe' '--user-data-dir=test-wv2'
    New-SampleRow 13 12 'msedgewebview2.exe' '--type=renderer'
    New-SampleRow 14 12 'msedgewebview2.exe' '--type=gpu-process --user-data-dir=test-wv2'
    New-SampleRow 15 12 'msedgewebview2.exe' '--type=utility'
    New-SampleRow 16 0 'msedgewebview2.exe' '--user-data-dir=unrelated'
    New-SampleRow 17 11 'codex.exe' 'NEVER_LOG_THIS'
    New-SampleRow 18 17 'node.exe'
    New-SampleRow 19 17 'git.exe'
)
$tree = @(Get-ZeroInventory 11 'test-wv2' $rows)
Assert-ZeroInventory $tree D $true
if ($tree.Count -ne 8 -or ($tree | ConvertTo-Json) -match 'NEVER_LOG_THIS') { throw 'Incorrect attribution or secret disclosure' }
if (@($tree | Where-Object group -eq 'ui').Count -ne 4 -or
    @($tree | Where-Object group -eq 'codex').Count -ne 2 -or
    @($tree | Where-Object group -eq 'git').Count -ne 1) { throw 'Accounting scope mismatch' }
$invalid = $false
try { Assert-ZeroInventory @($tree | Where-Object role -ne 'renderer') D $true }
catch { $invalid = $_.Exception.Message -match 'renderer' }
if (!$invalid) { throw 'Missing renderer went undetected' }

# Smoke the native counters against a real disposable host with one child.
$work = Join-Path $env:TEMP ("Zero sampler test " + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $work
$exe = Join-Path $work 'Fixture.exe'
Add-Type -OutputType WindowsApplication -OutputAssembly $exe -TypeDefinition @'
using System;
using System.IO;
using System.Diagnostics;
using System.Threading;
class Fixture {
    static void Main(string[] args) {
        if (args.Length == 0) {
            string path = Process.GetCurrentProcess().MainModule.FileName;
            Process.Start(new ProcessStartInfo(path, "child") { UseShellExecute = false });
            File.WriteAllText("ready", "{}");
            Thread.Sleep(200);
            File.WriteAllText("ready", "{\"projects\":20,\"threads\":1000,\"messages\":100000,\"longestThread\":10000}");
        }
        for (int i=0; i<600 && !File.Exists("quit"); i++) Thread.Sleep(50);
    }
}
'@
$report = & (Join-Path $PSScriptRoot 'Measure-Zero.ps1') -Mode A -Exe $exe -DataRoot $work -Trials 1 -SettleSeconds 0 -SampleSeconds 1
$record = Get-Content -LiteralPath (Join-Path $report.results '1\A.jsonl') -Tail 1 | ConvertFrom-Json
if ($record.processCount -lt 2 -or $record.privateMB -le 0 -or $report.fullSampleWindow) { throw 'Smoke sample incorrect' }
$warm = & (Join-Path $PSScriptRoot 'Measure-Zero.ps1') -Mode C -Exe $exe -DataRoot $work -Trials 2 -StartupOnly -TimeoutSeconds 3
if ($warm.count -ne 2 -or $warm.startupP95ms -le 0) { throw 'Startup timing failed' }
Write-Host "Sampler checks passed. Test evidence: $work"
