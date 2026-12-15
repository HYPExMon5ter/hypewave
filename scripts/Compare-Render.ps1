#Requires -Version 7.2
# Use release probes built with the same compiler, features, workload and machine.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string] $Before,
    [Parameter(Mandatory)][string] $After,
    [ValidateRange(1, 30)][int] $Pairs = 5,
    [string] $Output = (Join-Path $PSScriptRoot '../artifacts/render.csv')
)
$ErrorActionPreference = 'Stop'
$probes = @{before = (Resolve-Path -LiteralPath $Before).Path; after = (Resolve-Path -LiteralPath $After).Path}
$Output = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Output)
$null = New-Item -ItemType Directory -Path (Split-Path $Output) -Force
$reference = $null
$results = for ($i = 1; $i -le $Pairs; $i++) {
    $order = if ($i % 2) { 'before', 'after' } else { 'after', 'before' }
    foreach ($variant in $order) {
        $program = $probes[$variant]
        $lines = & $program --extended
        if ($LASTEXITCODE -ne 0) { throw "Probe failed on $variant run $i" }
        $rows = @($lines | ConvertFrom-Csv)
        if ($rows.Count -ne 7 -or $rows[0].active -ne '7') { throw "Expected seven extended test cases." }
        $work = $rows | Select-Object channels,mixes,all_builtin_fx,blocks,active | ConvertTo-Json -Compress
        if ($reference -and $reference -ne $work) { throw "The workloads do not match." }
        $reference = $work
        foreach ($row in $rows) {
            $row | Select-Object @{n='pair';e={$i}}, @{n='variant';e={$variant}}, *
        }
    }
}
$results | Export-Csv -LiteralPath $Output -NoTypeInformation -UseQuotes AsNeeded -Encoding utf8
Write-Output "Wrote $($results.Count) measurements to $Output"
