<p align="center"><img src="app/assets/vela.png" width="96" alt="Vela logo"></p>

# Vela

A fast, quiet browser for Windows, in the spirit of Arc and Zen: the page takes
the whole window, and everything else stays out of the way until you reach for it.

**[velabrowser.vercel.app](https://velabrowser.vercel.app)** is its website.

Vela started when I came across [Orbit](https://github.com/emilnator/orbit),
Emil's browser for the Mac (Rust and [gpui](https://www.gpui.rs/) around
Chromium), and found it a pity that it was not planned for Windows. Vela is my
take on bringing that idea to Windows. It borrows Orbit's ideas, shortcuts and
timings; the code is new, because almost everything under Orbit is Mac-specific.

> **Status: young (1.1).** It works for me as a daily driver, but expect rough
> edges. Bug reports and opinions are very welcome: [open an issue](https://github.com/sachag1/vela/issues).

![The page takes the whole window](docs/screenshots/page.png)

![Sidebar and window controls slide in over the page](docs/screenshots/sidebar.png)

![Command bar](docs/screenshots/command-bar.png)

![Settings](docs/screenshots/settings.png)

## What it does

- **The page, and nothing else.** No toolbar, no tab strip, no margins. Move the
  pointer to the left edge and the sidebar slides in over the page; move it to
  the top edge and the window controls drop down. `Ctrl+S` docks the sidebar.
- **Spaces, Essentials, pinned tabs and tabs**, as in Zen and Arc. A pinned tab
  has no page behind it until you open it.
- **Spaces of your own**: Vela starts with one, and the `+` at the bottom of the
  sidebar adds others. Click the active icon (or right-click any) to rename the
  space, pick its icon and its colour, which tints the sidebar, move it or delete
  it. When a space with tabs is deleted, Vela asks whether to keep them.
- **Hebrew and Arabic** read in their own direction, in titles and in the
  address bar.
- **Music player**: whatever a tab plays (YouTube, Spotify, any page with
  media controls) gets a pill above the spaces, with the site icon, previous,
  play/pause, next and mute. It follows the last tab that played, and that tab
  never falls asleep.
- **Command bar** (`Ctrl+T`, `Ctrl+L`): addresses, search, inline completion
  from your history, open tabs, history and bookmarks, search suggestions, a
  calculator, commands, site keywords (`gh rust`, `yt lofi`, `w vela`), and
  "ask an AI" (`ai how do I…`, `Ctrl+E`, or `Ctrl+Enter`).
- **Ad blocking** with [uBlock Origin Lite](https://github.com/uBlockOrigin/uBOL-home):
  one click in Settings installs it from its official repository and sets it to
  its strongest mode. A separate switch removes the ads inside Twitch streams,
  with the open source [vaft](https://github.com/ryanbr/TwitchAdSolutions) script.
- **Extensions** from the Chrome Web Store: paste a link in Settings › Extensions
  and Vela downloads it, keeps its Store identity, and loads it. Turn each one
  on or off, open its window or options page in a tab, or remove it. Only the
  recent format (Manifest V3) is loaded, and Vela does not vet them.
- **A quiet look**: dark tones, the Geist typeface, eight animated backgrounds
  when no page is open (a sunrise seen from space in five colors, an eclipse,
  liquid chrome, embers) with buttons and panels to match, four plain themes,
  and a discreet liquid glass whose refraction is the
  [liquid-glass-js](https://github.com/dashersw/liquid-glass-js) math ported
  from GLSL to Rust.
- **Downloads** (`Ctrl+J`): Vela's own panel instead of the engine's flyout,
  with progress, speed, pause, cancel, retry and search; a ring in the sidebar
  while a file is coming in.
- **Bookmarks in the sidebar**: the star next to the address puts a page in a
  folder of the sidebar, with the name, colour and icon you give it.
  `Ctrl+Shift+O` searches through all of them.
- **History** (`Ctrl+H`): a searchable panel over the page.
- **Side by side** (`Ctrl+Shift+E`): two tabs in one window, with a divider you
  can drag. The pair survives a restart.
- **Folders and tab names**: right-click a tab to put it in a folder,
  double-click it to rename it, and find recently closed tabs in their own list.
- **Page tools**: find in page, zoom remembered per site, print, reader mode
  (`Ctrl+Shift+L`), translation through Google when you ask, and camera,
  microphone, location and other permissions site by site.
- **Settings** (`Ctrl+,`): theme, glass, language, search engine, assistant,
  ad blocking level, clearing history and site data.
- **Tidy tabs**: a small language model groups your open tabs by topic, in
  folders it names. It runs on your computer. The model (about 72 MB) is
  downloaded once, the first time you accept it, and can be removed from
  Settings.
- **Overview** (`Ctrl+Shift+A`): the page steps back and the tabs of every space
  appear as thumbnails. Type to filter, drag to reorder. The clock goes back to
  an earlier day: take back one tab, or a whole space. The copies stay on your
  computer.
- **Floating video** (`Ctrl+Shift+P`): leave a tab that is playing a video and it
  carries on in a small window, then goes back to its place when you return.
- **Touch-ups** (`Ctrl+Shift+B`): hide an element of a site for good, or change
  its colours, font and text size, site by site.
- **Search inside the pages you read**, from the command bar and the history
  panel. The index is encrypted on your computer, follows your history when you
  clear it, and skips the banking, mail, messaging and health sites it knows. Turn it off in
  Settings.
- **Capture** (`Ctrl+Shift+S`): the whole page, the visible part or an area,
  copied and saved to your Pictures folder.
- **Link rules**: make a site always open in the same space.
- **A one-minute welcome tour** the first time, which you can skip and start
  again from Settings › About.
- **Keyboard first**: Orbit's shortcuts, with `Cmd` becoming `Ctrl`.
- **Import from Arc**: spaces, folders, tabs, Essentials and history, found on
  this computer or from Arc's own export file.
- **Import from your current browser**, from Settings: history and bookmarks
  from Chrome, Edge, Brave and Vivaldi, bookmark folders included; tabs too
  from Firefox; and spaces,
  Essentials, pinned tabs and icons from Zen. Passwords are never read.
- **Sleeping tabs**: a tab you have not looked at for ten minutes pauses and
  gives its memory back, and resumes when you return. Tabs playing sound stay
  awake.
- **Default browser**, if you want it: Settings › About, or the button at the
  bottom of the sidebar, registers Vela with Windows and opens the Windows
  page where you confirm. Links from other apps then open in the Vela window
  you already have.
- **An optional account** that keeps your computers in step as you go: spaces,
  pinned tabs, open tabs with their names and folders, history, bookmarks and
  their folders, extensions and settings are the
  same everywhere within a second or two. The tabs open on your other devices
  also show in Settings › Devices and in the command bar, and reopening one
  brings you back to the same place in the page, and in the video when the
  site allows it. Each kind of data can be turned off, devices can be renamed
  or removed, and private windows never sync. Passwords, cookies and page
  content are never sent, and the data is not end-to-end encrypted. Vela works the same without an account.
- **Updates**: when a newer release exists, a button appears at the bottom of
  the sidebar. Nothing is downloaded until you click it, and the download is
  checked against its SHA-256 before it replaces anything.

## How it is built

- **Shell:** Rust and gpui 0.2, the UI framework of the Zed editor (DirectX 11
  on Windows).
- **Engine:** Microsoft Edge WebView2, the Chromium that ships with Windows.
  That choice means H.264/AAC/HEVC, Widevine and PlayReady, passkeys through
  Windows Hello, the built-in password manager, and security updates from
  Microsoft, with a 21 MB executable. (A CEF prototype, as in Orbit, is in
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
Vela has no telemetry, and the account is optional: see [PRIVACY.md](PRIVACY.md), and
[SECURITY.md](SECURITY.md) before relying on it.

### Ad blocker and import

Both are in Settings (`Ctrl+,`, or the gear at the bottom of the sidebar):
**Privacy › Ad blocker › Install** downloads uBlock Origin Lite from its
official repository, and **Data** lists the browsers found on your computer,
each with an Import button. A shield at the bottom of the sidebar lights up
when the blocker is active.

No ad blocker catches everything, and sites change constantly: if an ad gets
through, the blocker's own settings (Privacy › Advanced) let you add lists.

## Code signing policy

Releases do not carry a Windows (Authenticode) signature yet. They are built on
GitHub Actions from this repository, list the SHA-256 of their files, and
updates are installed only if they carry Vela's own signature: see
[CODE_SIGNING.md](CODE_SIGNING.md).

## Shortcuts

| Keys | Action |
|---|---|
| `Ctrl+T` / `Ctrl+L` | New tab / edit the address (command bar) |
| `Ctrl+W` / `Ctrl+Shift+T` | Close tab / reopen closed tab |
| `Ctrl+Shift+N` | New private window (nothing is kept once it closes) |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Next / previous tab |
| `Ctrl+1`…`8`, `Ctrl+9` | Tab by position, last tab |
| `Alt+1`…`9`, `Ctrl+Alt+←/→` | Space by position, previous / next space |
| `Ctrl+S` | Dock or release the sidebar |
| `Ctrl+D` | Pin or unpin the tab |
| `Ctrl+Shift+C` | Copy the address without tracking parameters |
| `Ctrl+Shift+K` | Close unpinned tabs |
| `Alt+←/→`, `Ctrl+R`, `Ctrl+Shift+R` | Back / forward, reload, hard reload |
| `Ctrl+E` | Ask an AI |
| `Ctrl+,` | Settings |
| `Ctrl+J` | Downloads |
| `F11` | Full screen |
| `Ctrl+F`, `Ctrl+P`, `Ctrl` `+` / `-` / `0` | Find in page, print, zoom |
| `Ctrl+H` | History |
| `Ctrl+Shift+D` / `Ctrl+Shift+O` | Bookmark the page / show bookmarks |
| `Ctrl+Shift+E` | Two pages side by side |
| `Ctrl+Shift+L` | Reader mode |
| `Ctrl+Shift+A` | Overview of all tabs |
| `Ctrl+Shift+P` | Floating video |
| `Ctrl+Shift+B` | Touch-ups for this site |
| `Ctrl+Shift+S` | Capture the page |
| `F12` | DevTools (the engine's own) |

## Build from source

You need Rust (MSVC toolchain) and Visual Studio's "Desktop development with
C++" workload with a Windows SDK.

```powershell
cargo build --release -p vela
```

The two engine prototypes (`cargo build --release -p vela-wv2 -p vela-cef`)
also need CMake and Ninja, and download CEF (about 600 MB).

## Known limits

- The account's sign-in methods are being opened one at a time.
- "Continue here" restores the scroll position and, on ordinary players, the
  time of the video. YouTube resumes through its own `t=` address. Netflix,
  Disney+, Prime Video, Max and Spotify are left to resume by themselves from
  your account with them: their players do not accept being moved from
  outside. Pages that need a sign-in open on the other computer only if you
  are signed in there too, and form contents are never carried over.
- Synced data is encrypted in transit and at rest, not end to end (see
  [PRIVACY.md](PRIVACY.md)).
- No extension toolbar: extensions are managed from Settings › Extensions, and
  their window opens in a tab ("Open"). Manifest V2 extensions do not load.
- The Arc import was written from the documented format and tested on files made
  to match it, not yet on many real Arc installations: please report what does
  not come across.
- A capture stops at 100 million pixels, and pages that scroll inside a frame
  of their own are captured as you see them.
- Saved passwords cannot be listed or imported (a WebView2 limit).
- The glass refracts Vela's own backdrop, not the web page behind it.
- gpui takes about half a second to start; going lower means patching gpui.
- A second launch on the same profile exits.

## Support

Vela is a personal project. The most useful support is to try it, to
[report a bug](https://github.com/sachag1/vela/issues/new/choose), or to tell
me what you think of it.

## Credits

- [Orbit](https://github.com/emilnator/orbit) by Emil, for the idea, the
  shortcuts and the feel.
- [gpui](https://www.gpui.rs/) and the [Zed](https://zed.dev/) team.
- [liquid-glass-js](https://github.com/dashersw/liquid-glass-js) by dashersw.
- [uBlock Origin Lite](https://github.com/uBlockOrigin/uBOL-home) by Raymond Hill.

## License

[GPL-3.0](LICENSE), with no warranty: see the [legal notice](LEGAL.md).
Third-party notices are in [NOTICE.md](NOTICE.md) and
[THIRD-PARTY.md](THIRD-PARTY.md).

The screenshots show third-party websites; their names, logos and content
belong to their owners (the Wikipedia article is CC BY-SA 4.0). Vela is not
affiliated with Orbit, Zen, Arc, Microsoft or any site shown.
