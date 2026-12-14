#requires -Version 7.3
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateRange(1, [int]::MaxValue)][int]$AppPid,
    [ValidateRange(1, 3600)][int]$Seconds = 120,
    [ValidateRange(1, 60)][int]$IntervalSeconds = 5
)

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/Common.ps1"
. "$PSScriptRoot/ProcessTree.ps1"
$runDirectory = New-RunDirectory 'measure'
$log = Join-Path $runDirectory 'samples.jsonl'
$clock = [Diagnostics.Stopwatch]::StartNew()
$logical = [Environment]::ProcessorCount
try {
    $snapshot = @(Get-ProcessSnapshot)
    $root = Find-RootProcess $snapshot $AppPid
    $known = @{ $root.Key = $root }
    $samples = [Collections.Generic.List[object]]::new()
    do {
        $tree = @(Get-ObservedTree $snapshot $known)
        $at = $clock.Elapsed.TotalSeconds
        Write-Observation $log @{ Elapsed = $at; Tree = $tree }
        if ($tree.Key -notcontains $root.Key) { throw 'The target exited during sampling.' }

        $metrics = foreach ($row in $tree) {
            $process = Get-Process -Id $row.Id
            try {
                if ([Math]::Abs(($process.StartTime.ToUniversalTime() - $row.StartedUtc).TotalMilliseconds) -gt 1) {
                    throw "Process $($row.Id) changed during sampling."
                }
                [pscustomobject]@{
                    Group = Get-ProcessGroup $row $root.Key
                    Threads = $process.Threads.Count
                    CpuSeconds = $process.TotalProcessorTime.TotalSeconds
                    WorkingMiB = $process.WorkingSet64 / 1MB
                    PrivateMiB = $process.PrivateMemorySize64 / 1MB
                }
            } finally {
                $process.Dispose()
            }
        }
        $groups = @{}
        foreach ($group in $metrics | Group-Object Group) {
            $groups[$group.Name] = [pscustomobject]@{
                Processes = $group.Count
                Threads = ($group.Group | Measure-Object Threads -Sum).Sum
                CpuSeconds = ($group.Group | Measure-Object CpuSeconds -Sum).Sum
                WorkingMiB = ($group.Group | Measure-Object WorkingMiB -Sum).Sum
                PrivateMiB = ($group.Group | Measure-Object PrivateMiB -Sum).Sum
            }
        }
        Write-Observation $log @{ Elapsed = $at; LogicalProcessors = $logical; Groups = $groups }
        $samples.Add([pscustomobject]@{ Elapsed = $at; Groups = $groups })
        if ($tree.Count -ne $known.Count -or ($samples.Count -gt 1 -and $tree.Count -ne $initialCount)) {
            throw 'Process membership changed. Repeat with a stable tree.'
        }
        $initialCount = $tree.Count
        $elapsed = $at - $samples[0].Elapsed
        if ($elapsed -ge $Seconds) { break }
        Start-Sleep -Seconds ([Math]::Min($IntervalSeconds, $Seconds - $elapsed))
        $snapshot = @(Get-ProcessSnapshot)
    } while ($true)

    $result = foreach ($name in $samples[0].Groups.Keys | Sort-Object) {
        $series = @($samples | ForEach-Object { $_.Groups[$name] })
        $cpu = $series[-1].CpuSeconds - $series[0].CpuSeconds
        $working = $series | Measure-Object WorkingMiB -Average -Maximum
        $private = $series | Measure-Object PrivateMiB -Average -Maximum
        $threads = $series | Measure-Object Threads -Minimum -Maximum
        [pscustomobject]@{
            Group = $name
            Processes = $series[0].Processes
            ThreadsMin = $threads.Minimum
            ThreadsMax = $threads.Maximum
            CpuPct = [Math]::Round(100 * $cpu / $elapsed / $logical, 5)
            WorkingAvgMiB = [Math]::Round($working.Average, 2)
            WorkingPeakMiB = [Math]::Round($working.Maximum, 2)
            PrivateAvgMiB = [Math]::Round($private.Average, 2)
            PrivatePeakMiB = [Math]::Round($private.Maximum, 2)
        }
    }
    $result | Export-Csv -LiteralPath (Join-Path $runDirectory 'summary.csv') -Encoding utf8
    $result | Format-Table -AutoSize
    Write-Output ("{0} samples / {1:F2}s | {2}" -f $samples.Count, $elapsed, $runDirectory)
} catch {
    $failure = $_.Exception.Message
    $failure | Set-Content -LiteralPath (Join-Path $runDirectory 'error.txt') -Encoding utf8
    throw "Measurement failed. $failure Logs: $runDirectory"
}
