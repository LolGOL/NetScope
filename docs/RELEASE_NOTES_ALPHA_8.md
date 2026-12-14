# NetScope 0.1.0-alpha.8 — Radar Integration Update

Pre-release for Windows 11 x64.

- **Radar** adds opt-in StealthSurf analytics for summary, region and ASN scopes. The dashboard shows the selected window, returned scope, sample sufficiency and cache age. StealthSurf receives the outgoing IP address and the selected filters. A separate **Detect network** action reports what the server sees.
- **Capture Incident** can include a permitted Radar snapshot already in memory when you add the marker. Capturing an incident makes no Radar request. Radar analytics work independently of the local StealthSurf MCP adapter.
- Saved reports open offline. NetScope reads schema 1 reports from alpha.6 and alpha.7 and writes new captures in schema 2. JSON, Markdown and CSV exports omit the country, region and ASN filters. Aggregates and timestamps can still be identifying.
- Small samples can suppress statistics. Radar time buckets can overlap the local history, while reporting delay, local network membership and incident cause remain unknown. DPI summaries have their own unconfirmed scope and window.

## Validation and known limitations

**Ready with limitations.** Automated T3 and the Windows x64 package audit passed on the released EXE. The following manual checks still need confirmation.

- Launch on a clean Windows 11 x64 installation from a standard account with WebView2.
- Windows tray, global hotkey, notifications, launch at sign-in, wake from sleep with Radar enabled, native 125–150% DPI and font rendering, and window recovery after disconnecting a second monitor.
- Local capture when the Radar API is unavailable, followed by replay and JSON, Markdown and CSV export with Windows networking disconnected. Replay and export were exercised with WebView2 in offline mode.

The timing and completeness of Radar measurements, the scope and thresholds of nested samples, upstream caching, and live rate-limit and service-error behavior remain partially confirmed. [Validation report](https://github.com/LolGOL/NetScope/blob/main/docs/STAGE_09_E.md)

## Windows x64 download

Verify `NetScope-0.1.0-alpha.8-windows-x64.zip` against `SHA256SUMS.txt` before extracting it. Then verify the extracted EXE against the same manifest. Run it from a standard Windows account with Microsoft Edge WebView2 Runtime installed. The EXE is unsigned.

The SHA-256 of `SHA256SUMS.txt` is `cb2b60f30f673fa01e7e48207d3b7a0fb8785395b70e0b343aebaf7b5a54c650`.

The ZIP includes the NetScope MIT license, third-party notices, Rust standard library notices and the corresponding source archives for MPL 2.0 components.
