param(
    [Parameter(Mandatory)] [int] $AppId,
    [int] $Width,
    [int] $Height,
    [int] $SweepFrom,
    [switch] $Close
)
$ErrorActionPreference = 'Stop'
$app = Get-Process -Id $AppId
if ($Close) {
    [void]$app.CloseMainWindow()
    exit
}

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class LayoutWindow {
    [StructLayout(LayoutKind.Sequential)]
    public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr window);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(
        IntPtr window, IntPtr after, int x, int y, int width, int height, uint flags);
}
'@

$window = $app.MainWindowHandle
if ($window -eq [IntPtr]::Zero) { throw 'NetScope window unavailable' }
[void][LayoutWindow]::SetThreadDpiAwarenessContext([IntPtr](-4))
$frame = New-Object LayoutWindow+Rect
$client = New-Object LayoutWindow+Rect
[void][LayoutWindow]::GetWindowRect($window, [ref]$frame)
[void][LayoutWindow]::GetClientRect($window, [ref]$client)
$frameWidth = $frame.Right - $frame.Left - $client.Right
$frameHeight = $frame.Bottom - $frame.Top - $client.Bottom
$widths = if ($SweepFrom) {
    $direction = [Math]::Sign($Width - $SweepFrom)
    for ($next = $SweepFrom; ($Width - $next) * $direction -gt 0; $next += 19 * $direction) { $next }
    $Width
} else { $Width }
foreach ($next in $widths) {
    # Keep placement and stacking unchanged. Only resize the test window.
    if (![LayoutWindow]::SetWindowPos($window, [IntPtr]::Zero, 0, 0, ($next + $frameWidth), ($Height + $frameHeight), 0x16)) {
        throw 'SetWindowPos failed'
    }
    if ($SweepFrom) { Start-Sleep -Milliseconds 36 }
}
[void][LayoutWindow]::GetClientRect($window, [ref]$client)
@{
    width = $client.Right
    height = $client.Bottom
    dpi = [LayoutWindow]::GetDpiForWindow($window)
} | ConvertTo-Json -Compress
