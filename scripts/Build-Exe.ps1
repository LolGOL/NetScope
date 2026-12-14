#requires -Version 7.3
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/Common.ps1"
$runDirectory = New-RunDirectory 'exe'
$target = 'x86_64-pc-windows-msvc'
$previousTarget = $env:CARGO_TARGET_DIR
$previousFlags = $env:CARGO_ENCODED_RUSTFLAGS
Push-Location -LiteralPath (Join-Path $PSScriptRoot '..')
try {
    $env:CARGO_TARGET_DIR = Join-Path $PWD 'src-tauri/target'
    $separator = [char]0x1f
    $flags = if (Test-Path Env:CARGO_ENCODED_RUSTFLAGS) {
        $previousFlags -split $separator
    } elseif ($env:RUSTFLAGS) {
        $env:RUSTFLAGS -split ' '
    }
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
    # Rust panic locations can embed absolute Cargo registry and workspace paths.
    $remap = @(
        "--remap-path-prefix=$([IO.Path]::GetFullPath($cargoHome))=/cargo"
        "--remap-path-prefix=$($PWD.Path)=/netscope"
    )
    $env:CARGO_ENCODED_RUSTFLAGS = (@($flags) + $remap | Where-Object { $_ }) -join $separator
    Invoke-LoggedCommand 'tauri-build' 'npm.cmd' @(
        'run', 'tauri', '--', 'build', '--ci', '--no-bundle', '--target', $target, '--', '--locked', '--offline'
    )
    $builtExe = Join-Path $env:CARGO_TARGET_DIR "$target/release/netscope.exe"
    $candidate = Join-Path $runDirectory 'netscope.exe'
    Copy-Item -LiteralPath $builtExe -Destination $candidate
    (Get-FileHash -LiteralPath $candidate -Algorithm SHA256).Hash |
        Set-Content -LiteralPath (Join-Path $runDirectory 'sha256.txt') -Encoding utf8
    $candidate
} catch {
    throw "EXE build failed. $($_.Exception.Message) Logs: $runDirectory"
} finally {
    $env:CARGO_TARGET_DIR = $previousTarget
    $env:CARGO_ENCODED_RUSTFLAGS = $previousFlags
    Pop-Location
}
