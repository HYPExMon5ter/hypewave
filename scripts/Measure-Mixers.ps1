# Simultaneous, read-only CPU and memory sampling for two already running apps.
# Requires Windows Performance Counters and PowerShell 7. No process names, paths
# or IDs are written to disk. The PID + creation time keys are used in memory.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[a-z0-9-]+$')][string]$Scenario,
    [ValidateRange(1, 600)][int]$Intervals = 30,
    [ValidateRange(1, 60)][int]$PeriodSeconds = 2,
    [string]$OutputDirectory = (Join-Path $PSScriptRoot '../artifacts/bench')
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$logical = [Environment]::ProcessorCount
$null = New-Item -ItemType Directory -Path $OutputDirectory -Force
$destination = Join-Path $OutputDirectory "$Scenario.csv"
if (Test-Path -LiteralPath $destination) { throw "Choose a new scenario. $destination already exists." }

function Get-MixerProcessTree([object[]]$Processes, [string]$Root) {
    $roots = @($Processes | Where-Object { ($_.Name -replace '#[0-9]+$', '') -eq $Root })
    if ($roots.Count -ne 1) { throw "Expected exactly one $Root process, found $($roots.Count)." }
    $tree = @{}
    $tree[$roots[0].IDProcess] = $roots[0]
    do {
        $previousCount = $tree.Count
        foreach ($proc in $Processes) {
            $parent = $tree[$proc.CreatingProcessID]
            if ($null -ne $parent -and $proc.ElapsedTime -ge $parent.ElapsedTime) {
                $tree[$proc.IDProcess] = $proc
            }
        }
    } while ($tree.Count -ne $previousCount)
    $tree.Values
}

function Get-MixerCounters {
    $query = 'SELECT Name, IDProcess, CreatingProcessID, ElapsedTime, WorkingSetPrivate, PrivateBytes, PercentProcessorTime, Timestamp_Sys100NS FROM Win32_PerfRawData_PerfProc_Process'
    $counters = @(Get-CimInstance -Query $query | Where-Object { $_.IDProcess -gt 0 })
    $applications = [ordered]@{
        HYPEWave = @(Get-MixerProcessTree $counters 'HYPEWave')
        WaveLink = @(Get-MixerProcessTree $counters 'Elgato.WaveLink')
    }
    if ($counters.Name -contains 'WavelinkSEService') {
        $applications.WaveLink += @(Get-MixerProcessTree $counters 'WavelinkSEService')
    }
    $data = @{}
    foreach ($key in $applications.Keys) {
        $group = @($applications[$key])
        $data[$key] = [pscustomobject]@{
            Membership = ($group | Sort-Object IDProcess | ForEach-Object { "$($_.IDProcess)/$($_.ElapsedTime)" }) -join ','
            Processes = $group.Count
            Timestamp = [long]$group[0].Timestamp_Sys100NS
            Processor = ($group.PercentProcessorTime | Measure-Object -Sum).Sum
            PrivateWS = ($group.WorkingSetPrivate | Measure-Object -Sum).Sum / 1MB
            Commit = ($group.PrivateBytes | Measure-Object -Sum).Sum / 1MB
        }
    }
    $data
}

$before = Get-MixerCounters
$records = for ($i = 1; $i -le $Intervals; $i++) {
    Start-Sleep -Seconds $PeriodSeconds
    $after = Get-MixerCounters
    foreach ($key in 'HYPEWave', 'WaveLink') {
        $a = $before[$key]
        $b = $after[$key]
        # Both raw counters are in 100 ns units. Use the actual elapsed time.
        $wall = $b.Timestamp - $a.Timestamp
        $cpu = $b.Processor - $a.Processor
        if ($a.Membership -ne $b.Membership -or $wall -le 0 -or $cpu -lt 0) {
            throw "Unstable process tree or counter reset in $key interval $i. Let the applications settle and rerun."
        }
        [pscustomobject]@{
            Scenario = $Scenario
            Interval = $i
            App = $key
            Processes = $b.Processes
            LogicalCPUs = $logical
            Seconds = [math]::Round($wall / 1e7, 6)
            CPUSeconds = [math]::Round($cpu / 1e7, 6)
            MachinePct = [math]::Round(100 * $cpu / $wall / $logical, 5)
            PrivateWorkingSetMiB = [math]::Round($b.PrivateWS, 3)
            PrivateCommitMiB = [math]::Round($b.Commit, 3)
        }
    }
    $before = $after
}
$records | Export-Csv -NoTypeInformation -NoClobber -LiteralPath $destination
foreach ($group in ($records | Group-Object App)) {
    $seconds = ($group.Group.Seconds | Measure-Object -Sum).Sum
    $cpu = ($group.Group.CPUSeconds | Measure-Object -Sum).Sum
    [pscustomobject]@{
        App = $group.Name
        Processes = $group.Group[0].Processes
        Seconds = [math]::Round($seconds, 2)
        MachinePct = [math]::Round(100 * $cpu / $seconds / $logical, 4)
        PrivateWorkingSetMiB = [math]::Round(($group.Group.PrivateWorkingSetMiB | Measure-Object -Average).Average, 2)
        PrivateCommitMiB = [math]::Round(($group.Group.PrivateCommitMiB | Measure-Object -Average).Average, 2)
    }
}
