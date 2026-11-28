"""Importe dans Vela ce que Zen sait de vous, sans rien modifier dans Zen :

- les espaces, les « Essentials », les onglets épinglés et les onglets ouverts
  (zen-sessions.jsonlz4), avec leurs icônes ;
- l'historique et les favoris (places.sqlite), pour la barre de commande.

Les mots de passe ne sont pas lus : WebView2 n'offre aucun moyen d'en importer.

  python import_zen.py [dossier du profil Zen] [dossier de données de Vela]

Par défaut : le profil Zen par défaut, et %LOCALAPPDATA%\\Vela. Zen peut rester
ouvert : ses fichiers sont copiés avant d'être lus. À terme, cet import doit
passer dans l'application elle-même (comme `browser_import` chez Orbit).
"""

import base64
import configparser
import json
import os
import re
import shutil
import sqlite3
import sys
import tempfile
from pathlib import Path


def lz4_block(data: bytes) -> bytes:
    out = bytearray()
    i, n = 0, len(data)
    while i < n:
        token = data[i]; i += 1
        length = token >> 4
        if length == 15:
            while True:
                extra = data[i]; i += 1
                length += extra
                if extra != 255:
                    break
        out += data[i:i + length]; i += length
        if i >= n:
            break
        offset = data[i] | (data[i + 1] << 8); i += 2
        length = token & 15
        if length == 15:
            while True:
                extra = data[i]; i += 1
                length += extra
                if extra != 255:
                    break
        length += 4
        start = len(out) - offset
        if offset >= length:
            out += out[start:start + length]
        else:
            for k in range(length):
                out.append(out[start + k])
    return bytes(out)


def read_mozlz4(path: Path):
    raw = path.read_bytes()
    if raw[:8] != b"mozLz40\0":
        raise ValueError(f"{path} n'est pas un fichier mozLz4")
    return json.loads(lz4_block(raw[12:]))


def default_zen_profile() -> Path:
    root = Path(os.environ["APPDATA"]) / "zen"
    ini = configparser.ConfigParser()
    ini.read(root / "profiles.ini", encoding="utf-8")
    for section in ini.sections():
        if section.startswith("Install") and ini[section].get("Default"):
            return root / ini[section]["Default"]
    for section in ini.sections():
        if ini[section].get("Default") == "1" and ini[section].get("Path"):
            return root / ini[section]["Path"]
    raise SystemExit("profil Zen introuvable")


def clean(text) -> str:
    return re.sub(r"[\t\r\n]+", " ", text or "").strip()


def without_badge(title: str) -> str:
    """« (5) YouTube » -> « YouTube » : le compteur n'est pas le nom."""
    return re.sub(r"^\(\d+\+?\)\s*", "", title)


def save_icon(data_url: str, folder: Path, name: str):
    match = re.match(r"data:image/(png|x-icon|vnd\.microsoft\.icon|jpeg);base64,(.*)", data_url or "", re.S)
    if not match:
        return None  # SVG et autres : Vela affiche une initiale à la place
    extension = {"png": "png", "jpeg": "jpg"}.get(match.group(1), "ico")
    path = folder / f"{name}.{extension}"
    path.write_bytes(base64.b64decode(match.group(2)))
    return f"icons/{path.name}"


def import_session(profile: Path, data: Path, work: Path) -> dict:
    copy = work / "zen-sessions.jsonlz4"
    shutil.copy2(profile / "zen-sessions.jsonlz4", copy)
    session = read_mozlz4(copy)
    icons = data / "icons"
    icons.mkdir(parents=True, exist_ok=True)

    spaces = [{"id": space["uuid"], "name": space["name"]} for space in session.get("spaces", [])]
    known = {space["id"] for space in spaces}
    tabs = []
    for number, tab in enumerate(session.get("tabs", []), start=1):
        entries = tab.get("entries") or []
        if tab.get("zenIsEmpty") or not entries:
            continue
        entry = entries[min(max(tab.get("index", 1), 1), len(entries)) - 1]
        pinned_at = ((tab.get("_zenPinnedInitialState") or {}).get("entry") or {}).get("url")
        kind = "essential" if tab.get("zenEssential") else "pinned" if tab.get("pinned") else "normal"
        url = entry.get("url") or ""
        # Un onglet épinglé rouvre là où il a été épinglé.
        home = pinned_at if kind != "normal" and pinned_at else url
        if not home.startswith(("http://", "https://")):
            continue
        title = without_badge(clean(entry.get("title"))) or home
        image = tab.get("image") or (tab.get("_zenPinnedInitialState") or {}).get("image")
        tabs.append({
            "id": number,
            "space": tab.get("zenWorkspace") if tab.get("zenWorkspace") in known else (spaces[0]["id"] if spaces else ""),
            "kind": kind,
            "title": title,
            "url": home,
            "home": home,
            "icon": save_icon(image, icons, f"zen-{number}"),
        })
    first = next((tab["id"] for tab in tabs if tab["kind"] == "essential"), tabs[0]["id"] if tabs else None)
    return {"spaces": spaces, "current_space": 0, "tabs": tabs, "active": first, "next_id": len(session.get("tabs", [])) + 1}


def import_places(profile: Path, data: Path, work: Path):
    for name in ("places.sqlite", "places.sqlite-wal"):
        if (profile / name).exists():
            shutil.copy2(profile / name, work / name)
    database = sqlite3.connect(work / "places.sqlite")
    history = database.execute(
        """select url, title, visit_count, last_visit_date from moz_places
           where visit_count > 0 and hidden = 0 and url like 'http%'
           order by last_visit_date desc limit 25000""").fetchall()
    bookmarks = database.execute(
        """select p.url, b.title from moz_bookmarks b join moz_places p on p.id = b.fk
           where b.type = 1 and p.url like 'http%'""").fetchall()
    database.close()
    with open(data / "history.tsv", "w", encoding="utf-8", newline="\n") as file:
        for url, title, visits, last in history:
            file.write(f"{(last or 0) // 1_000_000}\t{visits}\t{clean(url)}\t{clean(title)}\n")
    with open(data / "bookmarks.tsv", "w", encoding="utf-8", newline="\n") as file:
        for url, title in bookmarks:
            file.write(f"{clean(url)}\t{clean(title)}\n")
    return len(history), len(bookmarks)


def main():
    profile = Path(sys.argv[1]) if len(sys.argv) > 1 else default_zen_profile()
    data = Path(sys.argv[2]) if len(sys.argv) > 2 else Path(os.environ["LOCALAPPDATA"]) / "Vela"
    data.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="vela-import-"))
    try:
        session = import_session(profile, data, work)
        target = data / "session.json"
        if target.exists():
            shutil.copy2(target, data / "session.avant-import.json")
        target.write_text(json.dumps(session, ensure_ascii=False, indent=1), encoding="utf-8")
        history, bookmarks = import_places(profile, data, work)
    finally:
        shutil.rmtree(work, ignore_errors=True)
    kinds = [tab["kind"] for tab in session["tabs"]]
    print(f"profil Zen : {profile.name}")
    print(f"espaces : {', '.join(space['name'] for space in session['spaces'])}")
    print(f"essentials : {kinds.count('essential')}, épinglés : {kinds.count('pinned')}, onglets : {kinds.count('normal')}")
    print(f"icônes : {sum(1 for tab in session['tabs'] if tab['icon'])} sur {len(kinds)}")
    print(f"historique : {history} adresses, favoris : {bookmarks}")
    print(f"écrit dans : {data}")


if __name__ == "__main__":
    main()
