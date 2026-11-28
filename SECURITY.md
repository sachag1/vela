# Security

Vela is an early, personal project. Please read this before relying on it.

## What to know

- **It has not been audited.** Treat it as experimental software.
- **The executable is not code-signed.** Windows SmartScreen will warn when you
  first run it. Only download it from this repository's
  [releases](https://github.com/sachag1/vela/releases); each release lists the
  SHA-256 of its files.
- **The web engine is Microsoft Edge WebView2**, the Chromium that ships with
  Windows. Pages run in its sandboxed processes, and it receives security
  updates from Microsoft through Windows, independently of Vela. Vela does not
  ship or patch a browser engine.
- **Updates** are offered in the app when a newer release is published here.
  The file is downloaded over HTTPS from this repository's releases only, and
  checked against the SHA-256 that GitHub reports for it before it replaces
  anything. This protects against a corrupted or tampered download; it does not
  protect against this GitHub account being compromised, as releases are not
  signed with a separate key.
- **Saved passwords** are stored by WebView2 in your profile, encrypted by
  Windows for your user account. Vela cannot read them.
- **Pop-up windows** that were not opened by a click are blocked.
- **Ad blocker**: uBlock Origin Lite is downloaded only when you ask, over
  HTTPS from its official repository, and checked against the SHA-256 GitHub
  reports for it before it is unpacked.
- **Extensions**: Vela loads any unpacked extension found in
  `%LOCALAPPDATA%\Vela\Extensions`. Only put extensions there that you trust.
- Published builds ignore the test switches (remote debugging port, scripted
  actions, alternative update source); see `app/src/dev.rs`.

## Reporting a vulnerability

Please do not open a public issue for a security problem. Use GitHub's
[private vulnerability reporting](https://github.com/sachag1/vela/security/advisories/new)
for this repository. I will answer as soon as I can.

Only the latest release is supported.
