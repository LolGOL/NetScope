# NetScope 0.1.0-alpha.7 — Desktop Experience

Pre-release for Windows 11 x64.

- Use the Windows tray to restore the existing NetScope window, capture an incident in the background, pause or resume monitoring, and exit.
- Enable a global capture hotkey and Windows notifications in **Settings → Desktop**.
- Optionally launch at sign-in for the current Windows user. NetScope restores the window position, size, and maximized state within the available work area.
- Monitoring resumes with fresh counter baselines after a pause or sleep boundary. A capture interrupted by sleep remains available with a partial coverage marker.
- NetScope prompts before discarding active or completed unsaved captures. Use **Save incident** in **Incidents** to keep a local copy.

Verify `NetScope-0.1.0-alpha.7-windows-x64.zip` against `SHA256SUMS.txt` before extracting it. Then verify the extracted `NetScope-0.1.0-alpha.7-windows-x64.exe` against the same manifest and run it from a standard Windows account. Microsoft Edge WebView2 Runtime is required. This build is unsigned. StealthSurf is optional. Its traffic counters retain the source's units, which have yet to be verified.

The ZIP includes the MIT license, third-party notices, Rust standard library notices, and the corresponding source archives for components covered by MPL 2.0. Release validation includes automated checks and seven Windows scenarios completed manually by the owner. [Validation report at the alpha.7 tag](https://github.com/LolGOL/NetScope/blob/v0.1.0-alpha.7/docs/STAGE_08_D.md)
