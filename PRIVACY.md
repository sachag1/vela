# Privacy

Vela has no account, no analytics, no telemetry and no server of its own.
Nothing about what you do in it is sent to its author.

## What stays on your computer

Everything, in `%LOCALAPPDATA%\Vela`:

| File or folder | What it is |
|---|---|
| `session.json` | Your spaces and tabs |
| `history.tsv`, `bookmarks.tsv` | Visited addresses and titles, and bookmarks imported from Zen, in plain text like any browser history |
| `icons\` | Site icons |
| `Profile\` | The engine's profile: cookies, site data, cache, and saved passwords (encrypted by Windows for your user account) |
| `Extensions\` | Extensions you installed, such as uBlock Origin Lite |
| `settings.json` | Optional settings |
| `vela.log` | A start-up log of the last launch (timings, errors); no addresses you visit |

Delete the folder to erase all of it.

## Requests Vela makes on its own

Besides loading the pages you ask for, Vela itself makes two kinds of request:

- **Search suggestions.** When what you type in the command bar is not an
  address, it is sent to your search engine's suggestion service (Google by
  default) to propose completions, as most browsers do. Turn it off in
  Settings › Search.
- **Update check.** A few seconds after start-up, Vela asks GitHub
  (`api.github.com`) for the latest published version of this repository. No
  identifier is sent beyond what any web request carries (your IP address).
  Nothing is downloaded unless you click the update button.

When you click Install or Update for the ad blocker, Vela downloads it from
its official repository on GitHub. When you check for updates in Settings, it
asks GitHub again.

"Ask an AI" opens your question in the AI service's own page, in a tab, only
when you choose that row.

## The engine

Pages are rendered by Microsoft Edge WebView2, which is part of Windows and has
its own behaviour, for example Microsoft Defender SmartScreen checks. That is
covered by Microsoft's privacy statement: <https://privacy.microsoft.com/>.

The sites you visit, and the extensions you install, have their own policies.
