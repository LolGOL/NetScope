function Get-ProcessSnapshot {
    # Read process identity and parentage only. Command lines can contain private data.
    Get-CimInstance -Query 'SELECT ProcessId, ParentProcessId, CreationDate, Name FROM Win32_Process' |
        Where-Object { $null -ne $_.CreationDate } |
        ForEach-Object {
            $started = $_.CreationDate.ToUniversalTime()
            [pscustomobject]@{
                Key = "$($_.ProcessId)/$($started.Ticks)"
                Id = $_.ProcessId
                ParentId = $_.ParentProcessId
                StartedUtc = $started
                Name = $_.Name
            }
        }
}

function Get-ObservedTree([object[]]$Snapshot, [hashtable]$Known) {
    $tree = @{}
    foreach ($row in $Snapshot | Sort-Object StartedUtc) {
        $parent = $tree[$row.ParentId]
        if ($Known.ContainsKey($row.Key) -or ($parent -and $parent.StartedUtc -le $row.StartedUtc)) {
            $tree[$row.Id] = $row
            $Known[$row.Key] = $row
        }
    }
    $tree.Values | Sort-Object Id
}

function Find-RootProcess([object[]]$Snapshot, [int]$AppPid) {
    $root = $Snapshot | Where-Object Id -eq $AppPid
    if (!$root) { throw "Process $AppPid is missing or its creation time is unavailable." }
    $root
}

function Get-ProcessGroup($Row, [string]$RootKey) {
    if ($Row.Key -eq $RootKey) { return 'App' }
    switch -Regex ($Row.Name) {
        '^msedgewebview2\.exe$' { 'WebView2' }
        '^stealthsurf.*\.exe$' { 'MCP' }
        default { 'Other' }
    }
}

function Write-Observation([string]$Path, $Data) {
    ConvertTo-Json -InputObject $Data -Depth 6 -Compress | Add-Content -LiteralPath $Path -Encoding utf8
}
