# NetScope 0.1.0-alpha.6 — First Public Alpha

NetScope is a passive Windows network diagnostics and incident recording tool. This preliminary alpha is intended for evaluation and feedback.

## Included

- **Windows monitoring** uses Windows IP Helper to show per-interface traffic and counters, IPv4/IPv6 routes, adapter addresses, and configured DNS servers.
- **StealthSurf integration** optionally reads local VPN session state, saved tunnel settings, raw counters, and limited diagnostic events.
- **Incident Engine** captures up to 60 seconds before a manual marker and up to 30 seconds after it. Review the timeline and source coverage, end a capture early, save it locally, or export JSON, Markdown, or CSV.
- The desktop UI includes light and dark themes, selectable traffic units, and compact navigation.

## Download and run

Use Windows 11 x64 with the Microsoft Edge WebView2 Runtime installed. Download `NetScope-0.1.0-alpha.6-windows-x64.zip`, extract it, and compare the EXE to the companion `.exe.sha256` file. For example:

```powershell
Get-FileHash .\NetScope-0.1.0-alpha.6-windows-x64.exe -Algorithm SHA256
```

The ZIP contains the application, MIT license, third-party notices, and the corresponding source archives for the five MPL 2.0 components. The EXE is unsigned (no Authenticode signature).

## Known limitations

- The units of the VPN and direct counters remain unconfirmed. NetScope displays their raw values.
- Full TCP/UDP connection monitoring is unavailable. The Connections page shows limited StealthSurf routing and DNS observations.
- The passive sources offer limited coverage. Incident observations can support investigation without establishing a root cause.
- Behavior after Windows sleep and on a clean Windows installation has yet to be verified. WebView2 Runtime is required.
- Portable operation has yet to be validated. Saved incidents and exports use the Windows user data directory. Review exports for sensitive context before sharing.
