# Security

Vela is an early, personal project. Please read this before relying on it.

## What to know

- **It has not been audited by a third party.** Treat it as experimental
  software.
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
  is installed only if it carries Vela's signature (Ed25519, over the version
  number and the SHA-256 of the file; the public key is in
  `app/src/update.rs`). The private key is not in the repository. A tampered
  download, or a file put in a release by someone who does not hold that key,
  is refused, and so is an older version served as a new one.
- **Saved passwords** are stored by WebView2 in your profile, encrypted by
  Windows for your user account. Vela cannot read them.
- **The optional account** signs you in on the provider's own page, in a tab
  (OAuth with PKCE, or a one-time code by e-mail): Vela never handles a
  password. The session is stored in `account.bin`, encrypted by Windows for
  your user account. On the service, row-level security lets an account read
  and write only its own row ([`backend/schema.sql`](backend/schema.sql)). The
  key in `app/src/account.rs` is a publishable key, not a secret: it gives
  access to nothing without a session. Synced data is not end-to-end
  encrypted; see [PRIVACY.md](PRIVACY.md).
- **Pop-up windows** that were not opened by a click are blocked, and a page
  can only open web addresses.
- **Tracking prevention** (the engine's own) is on: Balanced by default,
  Strict as a setting and always in private windows. SmartScreen stays on.
  Crash reports stay on your computer. Vela does not claim what the engine
  does not offer: no DNS over HTTPS setting, no blocking of all third-party
  cookies, no anti-fingerprinting.
- **Permissions** (camera, microphone, location, notifications…) are asked by
  the engine, per site, and refused without asking on pages that are not
  HTTPS. A private window forgets the answers when it closes.
- **The address bar** only opens web addresses, local files and the engine's
  own pages; anything else typed there is a search.
- **Ad blocker**: uBlock Origin Lite is downloaded only when you ask, over
  HTTPS from its official repository, and checked against the SHA-256 GitHub
  reports for it before it is unpacked.
- **Twitch ads**: a switch in the settings (on by default) adds the open-source
  [vaft](https://github.com/ryanbr/TwitchAdSolutions) script, embedded in
  the executable, never downloaded. It stops at once on any other site.
- **Extensions**: Vela loads any unpacked extension found in
  `%LOCALAPPDATA%\Vela\Extensions`. Only put extensions there that you trust.
  An extension installed from the Chrome Web Store is downloaded over HTTPS
  from Google, and installed only if the package is signed with the key its
  identifier is derived from. An extension that comes from your account is
  installed only after you accept it on that computer.
- Published builds ignore the test switches (remote debugging port, scripted
  actions, alternative update source); see `app/src/dev.rs`.

## Reporting a vulnerability

Please do not open a public issue for a security problem. Use GitHub's
[private vulnerability reporting](https://github.com/sachag1/vela/security/advisories/new)
for this repository. I will answer as soon as I can.

Only the latest release is supported.
