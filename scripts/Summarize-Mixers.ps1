# Recompute a combined estimate from one or more simultaneous samples.
[CmdletBinding()]
param(
    [string[]]$Path = @(
        (Join-Path $PSScriptRoot '../docs/benchmarks/metering.csv'),
        (Join-Path $PSScriptRoot '../docs/benchmarks/metering-repeat.csv')
    )
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$records = @(Import-Csv -LiteralPath $Path)
$logical = @($records.LogicalCPUs | Sort-Object -Unique)
if ($logical.Count -ne 1 -or [int]$logical[0] -lt 1) { throw 'Use measurements from the same CPU configuration.' }
foreach ($pair in ($records | Group-Object Scenario,Interval)) {
    if ($pair.Count -ne 2 -or 'HYPEWave' -notin $pair.Group.App -or 'WaveLink' -notin $pair.Group.App) {
        throw "Expected one row per mixer in interval $($pair.Name)."
    }
}
foreach ($group in ($records | Group-Object App)) {
    $rows = $group.Group
    $seconds = ($rows.Seconds | Measure-Object -Sum).Sum
    $cpu = ($rows.CPUSeconds | Measure-Object -Sum).Sum
    [pscustomobject]@{
        App = $group.Name
        Intervals = $rows.Count
        Seconds = [math]::Round($seconds, 2)
        MachinePct = [math]::Round(100 * $cpu / $seconds / [int]$logical[0], 4)
        PrivateWorkingSetMiB = [math]::Round(($rows.PrivateWorkingSetMiB | Measure-Object -Average).Average, 2)
        PrivateCommitMiB = [math]::Round(($rows.PrivateCommitMiB | Measure-Object -Average).Average, 2)
    }
}
