param([string]$Mode = "normal")
$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)
function Send-Frame($Frame) {
    [Console]::WriteLine(($Frame | ConvertTo-Json -Compress -Depth 12))
    [Console]::Out.Flush()
}
$lastId = 0
$initialized = $false
while ($null -ne ($line = [Console]::ReadLine())) {
    $request = ConvertFrom-Json $line
    if ($request.jsonrpc -ne "2.0") { exit 9 }
    if ($request.method -eq "notifications/initialized") {
        if ($null -ne $request.id) { exit 9 }
        $initialized = $true
        continue
    }
    if ($request.id -le $lastId) { exit 9 }
    $lastId = $request.id
    $result = $null
    switch ($request.method) {
        "initialize" {
            if ($request.params.protocolVersion -ne "2024-11-05") { exit 9 }
            $version = if ($Mode -eq "unsupported") { "2099-01-01" } else { "2025-03-26" }
            $result = @{protocolVersion = $version; capabilities = @{tools = @{}}; serverInfo = @{name = "fake"; version = "1"}}
        }
        "tools/list" {
            if (!$initialized) { exit 9 }
            if (!$request.params.cursor) {
                $result = @{tools = @(@{name = "diagnostics_run"}, @{name = "vpn_control"}); nextCursor = "page2"}
            } elseif ($request.params.cursor -eq "page2") {
                $result = @{tools = @(@{name = "vpn_status"})}
            } else { exit 9 }
        }
        "tools/call" {
            if ($Mode -eq "timeout") { Start-Sleep -Seconds 10 }
            if ($Mode -eq "closed") { exit 0 }
            if ($Mode -eq "malformed") {
                [Console]::WriteLine("{bad json without private text")
                continue
            }
            if ($Mode -eq "oversized") {
                [Console]::WriteLine("x" * 1050000)
                continue
            }
            if ($request.params.name -ne "vpn_status" -or $request.params.arguments.action -ne "status") {
                exit 9
            }
            [Console]::Error.WriteLine("synthetic private stderr, discarded")
            Send-Frame @{jsonrpc = "2.0"; method = "notifications/irrelevant"; params = @{ignored = $true}}
            Send-Frame @{jsonrpc = "2.0"; id = "sibling"; result = @{wrongId = $true}}
            $result = @{content = @(@{type = "text"; text = '{"phase":"connected","generation":17}'})}
        }
        default { exit 9 }
    }
    Send-Frame @{jsonrpc = "2.0"; id = $request.id; result = $result}
}
