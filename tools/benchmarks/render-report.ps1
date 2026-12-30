#requires -Version 7.0
# Read the opt-in JSONL logs without launching a player. Keep different runs,
# viewports and render modes separate. Missing GPU measurements stay blank.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string[]]$Path,
    [switch]$NamedCasesOnly
)
$ErrorActionPreference = 'Stop'
function Get-WindowMedian($Values) {
    $values = @($Values | Where-Object { $null -ne $_ } | Sort-Object)
    if (!$values.Count) { return }
    $i = $values.Count -shr 1
    [math]::Round(($values[$i] + $values[($values.Count - 1) -shr 1]) / 2, 4)
}

foreach ($file in $Path) {
    $rows = @(Get-Content -LiteralPath $file | ConvertFrom-Json | Where-Object {
        $_.seconds -gt 0 -and $_.submissions -gt 0 -and (!$NamedCasesOnly -or $_.case)
    })
    if (!$rows.Count) { throw "No complete measurement windows in $file" }
    foreach ($group in ($rows | Group-Object case,path,width,height,factor,nr_limit)) {
        $windows = $group.Group
        $first = $windows[0]
        $seconds = ($windows | Measure-Object seconds -Sum).Sum
        $result = [ordered]@{
            log = $file
            case = $first.case
            path = $first.path
            size = "$($first.width)x$($first.height)"
            factor = $first.factor
            nrLimit = $first.nr_limit
            windows = $windows.Count
            seconds = [math]::Round($seconds, 3)
            medianDxgiFps = Get-WindowMedian $windows.dxgi
        }
        foreach ($key in 'source','submissions','generated','nr') {
            $result["${key}PerSecond"] = [math]::Round(($windows | Measure-Object $key -Sum).Sum / $seconds, 2)
        }
        foreach ($key in 'late','blocked','retry','skipped','limited','repeated') {
            $result[$key] = ($windows | Measure-Object $key -Sum).Sum
        }
        foreach ($section in 'wall_ms','gpu_ms') {
            foreach ($stage in $first.$section.PSObject.Properties.Name) {
                $samples = @($windows | ForEach-Object { $_.$section.$stage } | Where-Object { $null -ne $_ })
                foreach ($q in 'p50','p95','p99') {
                    $result["${section}_${stage}_median_$q"] = Get-WindowMedian $samples.$q
                }
            }
        }
        [pscustomobject]$result
    }
}
