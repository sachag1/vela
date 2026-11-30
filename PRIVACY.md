# Privacy

Vela has no analytics and no telemetry. An account is optional: unless you
sign in, nothing about what you do in Vela is sent to its author, and
everything stays on your computer.

## What stays on your computer

Everything, in `%LOCALAPPDATA%\Vela`:

| File or folder | What it is |
|---|---|
| `session.json` | Your spaces and tabs |
| `history.tsv`, `bookmarks.tsv` | Visited addresses and titles, and bookmarks imported from another browser, in plain text like any browser history |
| `icons\` | Site icons |
| `Profile\` | The engine's profile: cookies, site data, cache, and saved passwords (encrypted by Windows for your user account) |
| `Extensions\` | Extensions you installed, such as uBlock Origin Lite |
| `settings.json` | Optional settings |
| `account.bin` | Only if you signed in: your session with the sync service, encrypted by Windows for your user account |
| `vela.log` | A start-up log of the last launch (timings, errors); no addresses you visit |

If you ask Vela to become your default browser, it also adds its name and
the path of its program to the Windows registry, for your user account only,
so that Windows can list it among your browsers. Nothing is written there
before you ask.

Delete the folder to erase all of it.

## Requests Vela makes on its own

Besides loading the pages you ask for, Vela itself makes two kinds of request:

- **Search suggestions.** When what you type in the command bar is not an
  address, it is sent to your search engine's suggestion service (Google by
  default) to propose completions, as most browsers do. Turn it off in
  Settings › Search.
- **Update check.** A few seconds after start-up, then every thirty minutes
  while it stays open, Vela asks GitHub (`api.github.com`) for the latest
  published version of this repository. No
  identifier is sent beyond what any web request carries (your IP address).
  Nothing is downloaded unless you click the update button.

When you click Install or Update for the ad blocker, Vela downloads it from
its official repository on GitHub. When you install an extension from
Settings › Extensions, Vela downloads it from Google's servers (the Chrome
Web Store), only when you ask. When you check for updates in Settings, it
asks GitHub again.

"Ask an AI" opens your question in the AI service's own page, in a tab, only
when you choose that row.

## The optional account

Settings › Account lets you sign in (with Google, GitHub or a code sent by
e-mail, depending on what is open at the time) so that your other computers
show the same spaces, pinned tabs and settings. You never have to: Vela works
the same without it.

**What is sent when you are signed in, and only then:**

- the names of your spaces;
- the address and title of your Essentials and pinned tabs;
- six settings: theme, glass, search engine, suggestions, assistant, ad
  blocking level;
- the name of the computer that made the last change, and its date.

**What is never sent:** your history, your ordinary tabs, your bookmarks, your
cookies and site data, your saved passwords.

**What the sign-in itself leaves on the service:** your e-mail address and,
with Google or GitHub, what they give to any "sign in with" (name, user name,
picture address); the dates of your sign-ins; and, in the service's technical
logs, the IP address they came from. Vela never sees your Google or GitHub
password.

**Where it is kept.** On a database hosted by Supabase in the European Union
(Frankfurt, Germany). Supabase acts as a processor for the author of Vela, an
individual, who is responsible for this data. Each account can only read and
write its own row (see [`backend/schema.sql`](backend/schema.sql), which is
the whole server side). The data is encrypted in transit and at rest, but not
end-to-end: as administrator of the database, the author could technically
read it. It is not used for anything but syncing, and is never sold or shared.

**How long, and how to erase it.** Until you delete it. Settings › Account ›
Delete erases the account and its row from the service at once; nothing is
erased on your computer. Signing out only removes the session from this
computer. To ask anything about your data, or to exercise your rights over it,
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
