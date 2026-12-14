function New-RunDirectory([string]$Name) {
    $stamp = [DateTime]::UtcNow.ToString('yyyyMMddTHHmmssfffZ')
    $suffix = [guid]::NewGuid().ToString('N').Substring(0, 8)
    $root = Join-Path $PSScriptRoot '..\.local\checks'
    (New-Item -ItemType Directory -Path (Join-Path $root "$stamp-$Name-$suffix") -Force).FullName
}

function Invoke-LoggedCommand([string]$Step, [string]$Program, [string[]]$Arguments) {
    $log = Join-Path $runDirectory "$Step.log"
    $PSNativeCommandUseErrorActionPreference = $false
    try {
        if ($Program -eq 'git') {
            # Keep locations and diagnostics from diff --check without printing changed lines.
            & $Program @Arguments 2>&1 | Where-Object { !$_.ToString().StartsWith('+') } > $log
        } else {
            & $Program @Arguments *> $log
        }
        if ($LASTEXITCODE -ne 0) {
            throw "Exit code $LASTEXITCODE."
        }
    } catch {
        $_.Exception.Message | Add-Content -LiteralPath $log -Encoding utf8
        throw "$Step failed. See $log"
    }
}
