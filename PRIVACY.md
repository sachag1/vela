# Privacy

Vela has no analytics and no telemetry. An account is optional: unless you
sign in, nothing about what you do in Vela is sent to its author, and
everything stays on your computer.

## What stays on your computer

Everything, in `%LOCALAPPDATA%\Vela`:

| File or folder | What it is |
|---|---|
| `session.json` | Your spaces, tabs, folders and the names you gave them |
| `favorites.json` | The folders of your bookmarks, and which bookmark is in which |
| `closed-tabs.json` | Tabs you closed recently, so that you can reopen them |
| `past\` | One copy a day of your spaces and tabs, for the last 14 days you used Vela, so that you can go back to them from the overview. Never sent anywhere, never a private window. Clearing the history clears it too |
| `downloads.json` | Your downloads list |
| `zoom.tsv` | The zoom you chose, site by site |
| `history.tsv`, `bookmarks.tsv` | Visited addresses and titles, and your bookmarks, in plain text like any browser history |
| `recall.db` | The text of the pages you read, to find them again by their content. Encrypted with a key protected by Windows for your user account. Never in a private window, and never for the banking, payment, mail, messaging, health and password manager sites Vela knows (a built-in list, which cannot name every site), nor for sign-in pages. Clearing a page or a period from the history clears it here too. Turn it off, or exclude a site, in Settings |
| `tweaks.json` | What you hid or changed on each site with Tweaks |
| `tidy.json` | Which folders tab sorting made, and the names it gave them |
| `tour.json` | Where you are in the welcome tour |
| `brain\` | Only if you accepted it: the language model that sorts tabs |
| `icons\` | Site icons |
| `Profile\` | The engine's profile: cookies, site data, cache, and saved passwords (encrypted by Windows for your user account) |
| `Extensions\` | Extensions you installed, such as uBlock Origin Lite |
| `settings.json` | Optional settings |
| `*.bak`, `*.bad` | The previous version of the session, settings and pinned favorites files, and a damaged one set aside, if that ever happens |
| `account.bin` | Only if you signed in: your session with the sync service, encrypted by Windows for your user account |
| `sync.json` | The name of this computer as your other devices see it, a random identifier for it, and what you chose to sync |
| `sync_state.json` | Only if you signed in: what this computer and your account last agreed on, so that changes can be merged. It holds the same things as what you chose to sync. After you sign out, only the addresses of open tabs that another computer had already moved on from are kept, so they don't overwrite the newer ones when you sign in again; nothing is kept if you delete the account |
| `vela.log` | A log of the last launch (timings, errors, that a page was put to sleep or loaded again); no addresses you visit |

If you ask Vela to become your default browser, it also adds its name and
the path of its program to the Windows registry, for your user account only,
so that Windows can list it among your browsers. Nothing is written there
before you ask.

Delete the folder to erase all of it.

## Requests Vela makes on its own

Besides loading the pages you ask for, Vela itself makes these requests:

- **Search suggestions.** When what you type in the command bar is not an
  address, it is sent to your search engine's suggestion service (Google by
  default) to propose completions, as most browsers do. Turn it off in
  Settings › Search.
- **Update check.** A few seconds after start-up, then every thirty minutes
  while it stays open, Vela asks GitHub (`api.github.com`) for the latest
  published version of this repository. No
  identifier is sent beyond what any web request carries (your IP address).
  Nothing is downloaded unless you click the update button.

The model that sorts tabs is downloaded from this repository on GitHub, once,
and only when you accept it. It then runs on your computer: neither your tabs
nor the text of your pages are sent anywhere to be sorted or searched.

When you click Install or Update for the ad blocker, Vela downloads it from
its official repository on GitHub. When you install an extension from
Settings › Extensions, Vela downloads it from Google's servers (the Chrome
Web Store), only when you ask. An extension listed in your account is
downloaded on another computer only after you say yes there. When you check for updates in Settings, it
asks GitHub again.

"Translate with Google" reopens the current page through Google Translate, in
the same tab, only when you choose it: Google then receives the address of the
page and its content. Vela refuses to do it for local addresses.

"Ask an AI" opens your question in the AI service's own page, in a tab, only
when you choose that row.

## The optional account

Settings › Account lets you sign in (with Google, GitHub or a code sent by
e-mail, depending on what is open at the time) so that your other computers
show the same spaces, pinned tabs and settings, and the tabs you have open, as
you change them. You never have to: Vela works the same without it.

**What is sent when you are signed in, and only then:**

- the names, icons and colours of your spaces;
- the address and title of your Essentials and pinned tabs;
- nine settings: theme, glass, search engine, suggestions, assistant, ad
  blocking level, language, strict tracking protection, sleeping tabs;
- the name of the computer that made the last change, and its date;
- your open tabs: for each tab open in an ordinary window, its address, its
  title, the space it is in, the name you gave it if you renamed it and the
  folder you filed it in (its name, colour and icon), in one list shared by all
  your computers, so that the sidebar shows the same tabs everywhere. The names
  you gave to pinned tabs travel in this same list. A tab is removed from the
  list only when you close it on one of your computers;
- for each tab open on this computer, as a separate record per device: how far
  down the page you scrolled (a number between 0 and 1) and, if it plays a
  video or a sound, the second it has reached. This is what lets another of
  your devices reopen a tab where you left it. It is replaced every time your
  tabs change and erased when you sign out, remove the device or turn "Open
  tabs" off;
- your history: the address, title, number of visits and date of last visit of
  the 5000 most recent pages, sent every 30 seconds or so. "Clear history"
  clears it on the service too;
- your bookmarks (address and title) and their folders (name, colour, icon,
  space and order);
- the Chrome Web Store extensions you installed (their identifier and name),
  never their files or their data;
- for each computer signed in to the account: the name you see in Settings ›
  Devices (the Windows computer name unless you change it), a random
  identifier, and the date it was last seen.

Settings › Devices decides what this computer sends and receives: live sync
as a whole, and open tabs, pinned tabs, spaces, history, bookmarks,
extensions and settings separately. Everything is on by default. A type turned
off stops sending and receiving on this computer only: what the account
already holds stays there until you clear it, and clearing the history
clears it on the account and on every computer. The same screen lists your devices and lets
you remove one: its open tabs are erased from the service, its session is
closed, and it is signed out.

**What is never sent:** the content of pages, what you type in them, your
cookies and site data, your saved passwords, your downloads list, site icons,
and anything from a private window: a private window has no account and syncs
nothing. Your history, bookmarks and extensions are sent only while their
switch in Settings › Devices is on.

**How changes travel.** Each signed-in Vela keeps one connection open to the
service. When something changes on your account, the service sends on it a
note saying only *what kind* of thing changed and on which device; Vela then
reads the change itself with your session. Only your own devices can listen
to your account.

**What the sign-in itself leaves on the service:** your e-mail address and,
with Google or GitHub, what they give to any "sign in with" (name, user name,
picture address); the dates of your sign-ins; and, in the service's technical
logs, the IP address they came from. Vela never sees your Google or GitHub
password.

**Where it is kept.** On a database hosted by Supabase in the European Union
(Frankfurt, Germany). Supabase acts as a processor for the author of Vela, an
individual, who is responsible for this data. Each account can only read and
write its own rows (see [`backend/schema.sql`](backend/schema.sql), which is
the whole server side). The data is encrypted in transit and at rest, but not
end-to-end: as administrator of the database, the author could technically
read it. It is not used for anything but syncing, and is never sold or shared.

**How long, and how to erase it.** Until you delete it. Settings › Account ›
Delete erases the account and everything it holds on the service at once
(spaces, pinned tabs, settings, open tabs, history, bookmarks, extensions,
devices); nothing is erased on your computer. Signing out removes the session from this computer and erases this
computer's open tabs and its entry in the list of devices. A device you remove
stays in the service's records for 30 days, marked as removed, so that it
cannot come back by itself; then it is erased. To ask anything about your data, or to exercise your rights over it,
open an [issue](https://github.com/sachag1/vela/issues) or, for anything
private, use the repository's
[private reporting](https://github.com/sachag1/vela/security/advisories/new).

The account is a free convenience, offered without any guarantee that it will
stay available. It is not intended for children under 16.

## The engine

Pages are rendered by Microsoft Edge WebView2, which is part of Windows and has
its own behaviour, for example Microsoft Defender SmartScreen checks. That is
covered by Microsoft's privacy statement: <https://privacy.microsoft.com/>.

The sites you visit, and the extensions you install, have their own policies.
