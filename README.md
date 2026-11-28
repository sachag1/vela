<p align="center"><img src="app/assets/vela.png" width="96" alt="Vela logo"></p>

# Vela

A fast, quiet browser for Windows, in the spirit of Arc and Zen: the page takes
the whole window, and everything else stays out of the way until you reach for it.

Vela started when I came across [Orbit](https://github.com/emilnator/orbit),
Emil's browser for the Mac (Rust and [gpui](https://www.gpui.rs/) around
Chromium), and found it a pity that it was not planned for Windows. Vela is my
take on bringing that idea to Windows. It borrows Orbit's ideas, shortcuts and
timings; the code is new, because almost everything under Orbit is Mac-specific.

> **Status: very early (v0.1).** It is a few days old. It works for me as a
> daily driver experiment, but expect rough edges. Bug reports and opinions are
> very welcome: [open an issue](https://github.com/sachag1/vela/issues).

![The page takes the whole window](docs/screenshots/page.png)

![Sidebar and window controls slide in over the page](docs/screenshots/sidebar.png)

![Command bar](docs/screenshots/command-bar.png)

## What it does

- **The page, and nothing else.** No toolbar, no tab strip, no margins. Move the
  pointer to the left edge and the sidebar slides in over the page; move it to
  the top edge and the window controls drop down. `Ctrl+S` docks the sidebar.
- **Spaces, Essentials, pinned tabs and tabs**, as in Zen and Arc. A pinned tab
  has no page behind it until you open it.
- **Command bar** (`Ctrl+T`, `Ctrl+L`): addresses, search, inline completion
  from your history, open tabs, history and bookmarks, search suggestions, a
  calculator, commands, site keywords (`gh rust`, `yt lofi`, `w vela`), and
  "ask an AI" (`ai how do I…`, `Ctrl+E`, or `Ctrl+Enter`).
- **Ad blocking** with [uBlock Origin Lite](https://github.com/uBlockOrigin/uBOL-home),
  loaded as an engine extension (not bundled, see below).
- **Liquid glass, kept discreet**: dark grey, no decoration. The refraction is
  the [liquid-glass-js](https://github.com/dashersw/liquid-glass-js) math,
  ported from GLSL to Rust.
- **Keyboard first**: Orbit's shortcuts, with `Cmd` becoming `Ctrl`.
- **Import from Zen**: spaces, Essentials, pinned tabs, tabs, icons, history
  and bookmarks.
- **Updates**: when a newer release exists, a button appears at the bottom of
  the sidebar. Nothing is downloaded until you click it, and the download is
  checked against its SHA-256 before it replaces anything.

## How it is built

- **Shell:** Rust and gpui 0.2, the UI framework of the Zed editor (DirectX 11
  on Windows).
- **Engine:** Microsoft Edge WebView2, the Chromium that ships with Windows.
  That choice means H.264/AAC/HEVC, Widevine and PlayReady, passkeys through
  Windows Hello, the built-in password manager, and security updates from
  Microsoft, with a 15 MB executable. (A CEF prototype, as in Orbit, is in
  `spikes/cef`; stock CEF has no H.264 and no DRM.)
- **The page is a native child window under the UI.** gpui draws on top and
  leaves a transparent hole where the page shows through. Sliding the sidebar
  or opening the command bar never resizes the page: only the edge of the hole
  and the clip region of the page window move, which costs nothing.
- **The engine runs on its own thread** and starts loading the first page
  before gpui has even initialised. On my machine (Ryzen 5 7500F) the first
  page is loaded about 0.35 s after launch and the window is on screen at about
  0.6 s; most of what remains is gpui's own start-up.

More detail, including every trap I fell into, is in
[docs/NOTES.fr.md](docs/NOTES.fr.md) (in French).

## Try it

Download `Vela-windows-x64.zip` from the
[latest release](https://github.com/sachag1/vela/releases/latest), unzip it
anywhere and run `vela.exe`. Windows 10 or 11, 64-bit; WebView2 is already
there on Windows 11.

The executable is not code-signed, so SmartScreen will warn on first launch
("More info", then "Run anyway").

Your data stays in `%LOCALAPPDATA%\Vela` (session, history, WebView2 profile).
Vela has no telemetry and no account: see [PRIVACY.md](PRIVACY.md), and
[SECURITY.md](SECURITY.md) before relying on it.

### Ad blocker

uBlock Origin Lite is not bundled. This downloads it from its official
repository into Vela's data folder; Vela loads it at the next start:

```powershell
python tools/install_ublock.py
```

A shield at the bottom of the sidebar lights up when it is active.

### Import from Zen

```powershell
python tools/import_zen.py
```

Zen can stay open. Passwords are not imported (WebView2 offers no way to).

## Shortcuts

| Keys | Action |
|---|---|
| `Ctrl+T` / `Ctrl+L` | New tab / edit the address (command bar) |
| `Ctrl+W` / `Ctrl+Shift+T` | Close tab / reopen closed tab |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Next / previous tab |
| `Ctrl+1`…`8`, `Ctrl+9` | Tab by position, last tab |
| `Alt+1`…`9`, `Ctrl+Alt+←/→` | Space by position, previous / next space |
| `Ctrl+S` | Dock or release the sidebar |
| `Ctrl+D` | Pin or unpin the tab |
| `Ctrl+Shift+C` | Copy the address without tracking parameters |
| `Ctrl+Shift+K` | Close unpinned tabs |
| `Alt+←/→`, `Ctrl+R`, `Ctrl+Shift+R` | Back / forward, reload, hard reload |
| `Ctrl+E` | Ask an AI |
| `F11` | Full screen |
| `Ctrl+F`, `Ctrl+P`, `Ctrl+J`, `F12`, zoom | The engine's own: find, print, downloads, DevTools |

## Build from source

You need Rust (MSVC toolchain) and Visual Studio's "Desktop development with
C++" workload with a Windows SDK.

```powershell
cargo build --release -p vela
```

The two engine prototypes (`cargo build --release -p vela-wv2 -p vela-cef`)
also need CMake and Ninja, and download CEF (about 600 MB).

## Known limits

- The interface is in English or French, following Windows (or `{"language": "en"}` in
  `%LOCALAPPDATA%\Vela\settings.json`). A second launch on the same profile exits.
- No extension UI yet: uBlock Origin Lite runs with its default lists; its
  dashboard opens from the command bar ("ad blocker") or the shield in the sidebar.
- No split view, folders, tab renaming, reader mode, downloads list, settings
  page, private windows or default-browser registration yet.
- Saved passwords cannot be listed or imported (a WebView2 limit).
- The glass refracts Vela's own backdrop, not the web page behind it.
- gpui takes about half a second to start; going lower means patching gpui.

## Credits

- [Orbit](https://github.com/emilnator/orbit) by Emil, for the idea, the
  shortcuts and the feel.
- [gpui](https://www.gpui.rs/) and the [Zed](https://zed.dev/) team.
- [liquid-glass-js](https://github.com/dashersw/liquid-glass-js) by dashersw.
- [uBlock Origin Lite](https://github.com/uBlockOrigin/uBOL-home) by Raymond Hill.

## License

[GPL-3.0](LICENSE), with no warranty. Third-party notices are in
[NOTICE.md](NOTICE.md) and [THIRD-PARTY.md](THIRD-PARTY.md).

The screenshots show third-party websites; their names, logos and content
belong to their owners (the Wikipedia article is CC BY-SA 4.0). Vela is not
affiliated with Orbit, Zen, Arc, Microsoft or any site shown.
