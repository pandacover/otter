# Independent in-process sampler for latency.mjs before/after lifecycle measurements.
param(
    [Parameter(Mandatory)][int]$RootId,
    [Parameter(Mandatory)][string]$WebViewProfile,
    [Parameter(Mandatory)][string]$Directory,
    [Parameter(Mandatory)][int]$Seconds
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'Sampler.ps1')
$process = Get-Process -Id $RootId
Measure-ZeroIdle $process $WebViewProfile C $Directory $Seconds | ConvertTo-Json -Compress
