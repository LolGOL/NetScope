#requires -Version 7.3
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateRange(1, [int]::MaxValue)][int]$AppPid,
    [ValidateSet('WebView2', 'MCP', 'Other')][string[]]$Require = @(),
    [ValidateRange(1, 600)][int]$ExitTimeoutSeconds = 60,
    [ValidateRange(1, 60)][int]$ChildGraceSeconds = 10
)

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/Common.ps1"
. "$PSScriptRoot/ProcessTree.ps1"
$runDirectory = New-RunDirectory 'lifecycle'
$log = Join-Path $runDirectory 'tree.jsonl'
$clock = [Diagnostics.Stopwatch]::StartNew()
try {
    $snapshot = @(Get-ProcessSnapshot)
    $root = Find-RootProcess $snapshot $AppPid
    $known = @{ $root.Key = $root }
    $tree = @(Get-ObservedTree $snapshot $known)
    Write-Observation $log @{ Elapsed = $clock.Elapsed.TotalSeconds; Tree = $tree }
    $children = @($tree | Where-Object Key -ne $root.Key)
    if (!$children.Count) { throw 'No child processes were observed before exit.' }
    $groups = @($children | ForEach-Object { Get-ProcessGroup $_ $root.Key })
    foreach ($group in $Require) {
        if ($groups -notcontains $group) { throw "Required group not observed: $group." }
    }

    Write-Host "Watching PID $AppPid. Exit the application through its normal UI."
    $clock.Restart()
    $exitAt = $null
    do {
        Start-Sleep -Seconds 1
        $snapshot = @(Get-ProcessSnapshot)
        $tree = @(Get-ObservedTree $snapshot $known)
        $elapsed = $clock.Elapsed.TotalSeconds
        Write-Observation $log @{ SecondsSinceReady = $elapsed; Tree = $tree }
        if ($null -eq $exitAt -and $tree.Key -notcontains $root.Key) { $exitAt = $elapsed }
        if (!$tree.Count) { break }
        if ($null -eq $exitAt -and $elapsed -ge $ExitTimeoutSeconds) {
            throw 'The parent did not exit within the timeout.'
        }
        if ($null -ne $exitAt -and $elapsed - $exitAt -ge $ChildGraceSeconds) {
            throw "Observed child processes still running: $($tree.Id -join ', ')."
        }
    } while ($true)
    Write-Output "Process lifecycle OK ($($known.Count - 1) observed descendants) | $runDirectory"
} catch {
    $failure = $_.Exception.Message
    $failure | Set-Content -LiteralPath (Join-Path $runDirectory 'error.txt') -Encoding utf8
    throw "Process lifecycle failed. $failure Logs: $runDirectory"
}
