# NetScope 0.1.0-alpha.6 — First Public Alpha

NetScope is a passive Windows network diagnostics and incident recording tool. This preliminary alpha is intended for evaluation and feedback.

## Included

- **Windows monitoring** uses Windows IP Helper to show per-interface traffic and counters, IPv4/IPv6 routes, adapter addresses, and configured DNS servers.
- **StealthSurf integration** optionally reads local VPN session state, saved tunnel settings, raw counters, and limited diagnostic events.
- **Incident Engine** captures up to 60 seconds before a manual marker and up to 30 seconds after it. Review the timeline and source coverage, end a capture early, save it locally, or export JSON, Markdown, or CSV.
- The desktop UI includes light and dark themes, selectable traffic units, and compact navigation.

## Download and run

Use Windows 11 x64 with the Microsoft Edge WebView2 Runtime installed. Download `NetScope-0.1.0-alpha.6-windows-x64.zip` and `SHA256SUMS.txt`.

1. Check the ZIP before extracting it. Compare the output with the line for the ZIP in `SHA256SUMS.txt`.

   ```powershell
   Get-FileHash -LiteralPath .\NetScope-0.1.0-alpha.6-windows-x64.zip -Algorithm SHA256
   ```

2. Extract the ZIP. In the extraction directory, verify the EXE against its line in `SHA256SUMS.txt`, then launch it.

   ```powershell
   Get-FileHash -LiteralPath .\NetScope-0.1.0-alpha.6-windows-x64.exe -Algorithm SHA256
   ```

The ZIP contains the unsigned application (no Authenticode signature), `LICENSE`, `THIRD_PARTY_NOTICES.txt`, `licenses/Rust-COPYRIGHT-library.html`, and the five corresponding MPL 2.0 source archives under `mpl-source/`.

## Known limitations

- The units of the VPN and direct counters remain unconfirmed. NetScope displays their raw values.
- Full TCP/UDP connection monitoring is unavailable. The Connections page shows limited StealthSurf routing and DNS observations.
- The passive sources offer limited coverage. Incident observations can support investigation without establishing a root cause.
- Behavior after Windows sleep and on a clean Windows installation has yet to be verified. WebView2 Runtime is required.
- Portable operation has yet to be validated. Saved incidents and exports use the Windows user data directory. Review exports for sensitive context before sharing.
