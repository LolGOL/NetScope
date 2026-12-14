#requires -Version 7.3
[CmdletBinding()]
param(
    [ValidateSet('T1', 'T2', 'T3')][string]$Tier = 'T1',
    [ValidateSet('Docs', 'Rust', 'Frontend')][string]$Area = 'Docs',
    [ValidateNotNullOrEmpty()][string]$RustFilter
)

$ErrorActionPreference = 'Stop'
if ($Tier -ne 'T1' -and $PSBoundParameters.ContainsKey('Area')) {
    throw '-Area applies only to T1.'
}
if ($RustFilter -and ($Tier -ne 'T1' -or $Area -ne 'Rust')) {
    throw '-RustFilter applies only to T1 Rust.'
}

. "$PSScriptRoot/Common.ps1"
$runDirectory = New-RunDirectory $Tier
$manifest = 'src-tauri/Cargo.toml'
$cargoFlags = @('--manifest-path', $manifest, '--locked', '--offline')
Push-Location -LiteralPath (Join-Path $PSScriptRoot '..')
try {
    Invoke-LoggedCommand 'git-diff' 'git' @('diff', '--no-color', '--check')
    Invoke-LoggedCommand 'git-index' 'git' @('diff', '--no-color', '--cached', '--check')

    $syntaxLog = Join-Path $runDirectory 'powershell-syntax.log'
    foreach ($script in Get-ChildItem -LiteralPath $PSScriptRoot -Filter '*.ps1' -File) {
        $parseErrors = $null
        [void][System.Management.Automation.Language.Parser]::ParseFile($script.FullName, [ref]$null, [ref]$parseErrors)
        if ($parseErrors) {
            $parseErrors | Format-List | Out-File -LiteralPath $syntaxLog -Append
        }
    }
    if (Test-Path -LiteralPath $syntaxLog) {
        throw "PowerShell parsing failed. Log: $syntaxLog"
    }

    if ($Tier -ne 'T1' -or $Area -eq 'Rust') {
        Invoke-LoggedCommand 'rustfmt' 'cargo' @('fmt', '--manifest-path', $manifest, '--check')
        $testArgs = @('test') + $cargoFlags
        if ($RustFilter) { $testArgs += $RustFilter }
        Invoke-LoggedCommand 'cargo-test' 'cargo' $testArgs
    }
    if ($Tier -ne 'T1' -or $Area -eq 'Frontend') {
        Invoke-LoggedCommand 'npm-test' 'npm.cmd' @('test')
    }
    if ($Tier -eq 'T1' -and $Area -eq 'Frontend') {
        Invoke-LoggedCommand 'typecheck' 'npm.cmd' @('run', 'typecheck')
    }
    if ($Tier -ne 'T1') {
        Invoke-LoggedCommand 'clippy' 'cargo' (@('clippy') + $cargoFlags + @('--all-targets', '--', '-D', 'warnings'))
        Invoke-LoggedCommand 'prettier' '.\node_modules\.bin\prettier.cmd' @(
            '--check', '--ignore-unknown', 'src', 'tests', 'index.html', 'package.json', 'tsconfig.json', 'vite.config.ts'
        )
    }
    if ($Tier -eq 'T2') {
        Invoke-LoggedCommand 'vite-build' 'npm.cmd' @('run', 'build')
    }
    if ($Tier -eq 'T3') {
        $candidate = & "$PSScriptRoot/Build-Exe.ps1"
        $candidate | Set-Content -LiteralPath (Join-Path $runDirectory 'candidate.txt') -Encoding utf8
        Invoke-LoggedCommand 'mcp-smoke' 'cargo' (@('test') + $cargoFlags + @('vpn::tests::installed_', '--', '--ignored'))
        $smokeLog = Join-Path $runDirectory 'mcp-smoke.log'
        foreach ($test in @('installed_cli_smoke', 'installed_adapter_observation')) {
            if (!(Select-String -LiteralPath $smokeLog -SimpleMatch "test vpn::tests::$test ... ok" -Quiet)) {
                throw "Missing passing smoke test $test. See $smokeLog"
            }
        }
        $layoutArgs = @('tests/layout-check.mjs', '--exe', $candidate)
        Invoke-LoggedCommand 'layout-system' 'node' $layoutArgs
        Invoke-LoggedCommand 'layout-vpn' 'node' ($layoutArgs + @('--vpn'))
    }
    $label = switch ($Tier) {
        'T1' { "T1 $Area" }
        'T3' { 'T3 automated checks' }
        default { $Tier }
    }
    Write-Output "$label OK | $runDirectory"
} finally {
    Pop-Location
}
