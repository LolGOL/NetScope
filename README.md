# NetScope

[Русская версия](README_RU.md)

A passive network diagnostics and incident recording tool for Windows 11 x64. NetScope is for people troubleshooting intermittent slowdowns, video stalls, or suspected VPN interruptions who want system observations from around the time of the event.

[Download 0.1.0-alpha.8 for Windows x64](https://github.com/LolGOL/NetScope/releases/tag/v0.1.0-alpha.8)

## Screenshots

![NetScope Overview with example interface traffic](screenshots/overview.png)

NetScope 0.1.0-alpha.6 with synthetic telemetry. [VPN](screenshots/vpn.png) · [Interfaces](screenshots/interfaces.png) · [Routes](screenshots/routes.png) · [Connections](screenshots/connections.png) · [DNS](screenshots/dns.png) · [Incidents](screenshots/incidents.png) · [Settings](screenshots/settings.png)

## What NetScope does

NetScope passively samples Windows network state and keeps a short history in memory. Mark an incident to correlate a slowdown with changes in interface traffic, routes, DNS settings, or available VPN observations. NetScope leaves Windows network settings and the VPN under your control. Its observations provide context for investigation. The cause of a problem may remain unknown.

### Key features

- **Overview** charts the last 60 seconds of download and upload on one selected interface. Automatic selection prefers an active physical interface.
- **Interfaces, Routes and DNS** show current Windows snapshots. DNS shows configured servers per interface.
- **VPN and Connections** show optional StealthSurf telemetry and limited diagnostic and routing events.
- **Incidents** records a window around a manual marker and supports local JSON, Markdown, and CSV exports.
- **Settings** controls theme, navigation density, traffic units, and the visibility of technical details.

### Windows data sources

| Windows IP Helper API | Available observations |
| --- | --- |
| `GetIfTable2` | Interface state, link speed, and cumulative counters used to calculate per-interface rates |
| `GetIpForwardTable2` | IPv4 and IPv6 route tables |
| `GetAdaptersAddresses` | Adapter addresses and configured DNS servers |

[Data sources and limitations (Russian)](docs/DATA_SOURCES.md)

### StealthSurf integration

When a compatible installation is available, NetScope reads the local StealthSurf MCP interface and limited diagnostic logs. It can display reported session state, saved tunnel parameters, counters, and selected events. **Connections** is a limited view of StealthSurf routing and DNS observations. System monitoring remains available when the adapter is unavailable. Set `NETSCOPE_DISABLE_VPN=1` in NetScope's launch environment to disable the integration for that process.

### Incident recording and export

Select **Capture Incident** in **Overview** or **Incidents**. NetScope retains up to 60 seconds before the marker and records up to 30 seconds after it. **Finish early** ends the observation window and keeps the available data. Review the timeline, observations, and source coverage in **Incidents**. **Save incident** writes a redacted JSON file to the app's local data directory. Export writes JSON, Markdown, or CSV to its `exports` directory and shows the path.

### Privacy and security

NetScope is designed for a standard Windows account. It reads operating-system and optional VPN telemetry without packet capture, TLS interception, or network configuration changes. Observation history stays in memory by default. Saving or exporting writes local files on request. Redacted exports still contain timing and traffic patterns. Review every export before sharing it. [Data handling (Russian)](docs/SECURITY.md) · [Security reporting](SECURITY.md)

## StealthSurf Radar

Radar starts off in a new profile. In **Radar**, choose a summary, region, or ASN scope and enable the source. Requests expose the originating IP and selected filters to StealthSurf. Radar works independently of the local StealthSurf MCP adapter. **Detect network** runs a separate request. Scheduled analytics normally refresh every 15 minutes.

**Capture Incident** reads a permitted Radar snapshot from the cache at the marker. Saved reports replay locally and include sample and timing limitations. JSON, Markdown and CSV exports omit the country, region and ASN filter values. Aggregates and timestamps can still be identifying. NetScope also opens reports saved by alpha.6 and alpha.7. [Radar contract and data handling](docs/RADAR_API.md#реализация-stage-09-d)

## Desktop Experience

Use the Windows tray icon to restore the single NetScope window, start a capture, open Incidents or Settings, pause monitoring, or exit. Monitoring continues while the window is hidden. Resuming monitoring starts a fresh rate baseline and marks the gap in the capture history.

In **Settings → Desktop**, you can enable a global capture hotkey, capture notifications, minimize or close to tray, and launch at Windows sign-in. These options are off by default. Windows startup applies to the current user. Select **Register this copy** if you move a registered EXE.

NetScope restores its window placement within the available work area. After a sleep boundary it starts a fresh monitoring interval and marks an interrupted incident as partial. Before exiting, NetScope warns about active and completed unsaved captures.

## Run or build

The Windows x64 EXE contains the UI and requires the Microsoft Edge WebView2 Runtime. Run it from a standard Windows account. For alpha.8, check the SHA-256 of `NetScope-0.1.0-alpha.8-windows-x64.zip` before extraction, then check the extracted `NetScope-0.1.0-alpha.8-windows-x64.exe` against the same `SHA256SUMS.txt`. The EXE is unsigned.

Building requires Rust MSVC, Visual C++ Build Tools, a Windows SDK, Node.js and npm. The release script runs in PowerShell 7.3 or later and uses cached Cargo dependencies. On a fresh checkout, fill the Cargo cache before running it.

```powershell
npm.cmd ci
cargo fetch --locked --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-msvc
./scripts/Build-Exe.ps1
```

## Usage

1. Open **Overview**, select an interface, and wait for two samples. `0 B/s` means the counter held steady. `N/A` means a usable measurement was unavailable.
2. Use **Interfaces**, **Routes**, and **DNS** to inspect Windows snapshots. Open **VPN** for the optional StealthSurf feed.
3. Mark a symptom with **Capture Incident**. Inspect coverage and the timeline before saving or exporting.

## Known limitations

- VPN and direct counters are displayed as raw values because their units are unconfirmed.
- Full TCP/UDP connection monitoring is unavailable. The passive sources have limited coverage and cannot identify the resolver an application actually used.
- The EXE has no Authenticode signature. Portable operation has yet to be validated.

## License

NetScope's own code is MIT-licensed, © 2026 KindNessQwQ. [MIT License](LICENSE)

## Third-party notices

Dependency licenses and attribution are documented in [Third-party notices](THIRD_PARTY_NOTICES.md). The Windows ZIP includes the notices and corresponding MPL 2.0 source archives.

## Project status

**0.1.0-alpha.8** is the Radar Integration pre-release. [Validation and known limitations](docs/STAGE_09_E.md) · [Public releases](https://github.com/LolGOL/NetScope/releases)

[Changelog](CHANGELOG.md) · [Roadmap (Russian)](ROADMAP.md) · [Development checks (Russian)](docs/DEVELOPMENT.md)
