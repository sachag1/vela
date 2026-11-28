"""Fabrique les captures du README, en arrière-plan, sur une session de
démonstration (aucune donnée personnelle).

  python demo_shots.py      ->  docs/screenshots/*.png
"""

import json
import os
import shutil
import struct
import subprocess
import time
import zlib
from pathlib import Path

import shot

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
DATA = HERE / "out" / "data-demo"
SHOTS = ROOT / "docs" / "screenshots"
EXE = ROOT / "target" / "release" / "vela.exe"

SPACES = [{"id": "home", "name": "Home"}, {"id": "work", "name": "Work"}]
TABS = [
    ("essential", "home", "YouTube", "https://www.youtube.com/"),
    ("essential", "home", "GitHub", "https://github.com/"),
    ("essential", "home", "Wikipedia", "https://en.wikipedia.org/"),
    ("essential", "home", "Hacker News", "https://news.ycombinator.com/"),
    ("pinned", "home", "The Rust Programming Language", "https://www.rust-lang.org/"),
    ("pinned", "home", "gpui", "https://www.gpui.rs/"),
    ("pinned", "home", "MDN Web Docs", "https://developer.mozilla.org/en-US/"),
    ("normal", "home", "Vela (constellation)", "https://en.wikipedia.org/wiki/Vela_(constellation)"),
    ("normal", "home", "Orbit Browser", "https://browsewithorbit.com/"),
    ("normal", "home", "Zed", "https://zed.dev/"),
]


def session(active):
    return {
        "spaces": SPACES,
        "current_space": 0,
        "active": active,
        "tabs": [{"id": index + 1, "space": space, "kind": kind, "title": title, "url": url, "home": url}
                 for index, (kind, space, title, url) in enumerate(TABS)],
    }


def run(name, actions, wait, keep_session=True):
    env = dict(os.environ, VELA_DEV_BACKGROUND="1", VELA_MUTE="1", VELA_DATA_DIR=str(DATA),
               VELA_DEV_ACTIONS=actions, VELA_FAKE_VERSION="99.0.0")
    process = subprocess.Popen([str(EXE)], env=env, stdout=subprocess.DEVNULL,
                               stderr=subprocess.DEVNULL)
    try:
        deadline = time.monotonic() + wait
        while time.monotonic() < deadline:
            if shot.on_screen_windows(process.pid):
                raise SystemExit("fenêtre apparue à l'écran : arrêt")
            time.sleep(0.1)
        if name:
            hwnd = shot.main_window(process.pid)
            width, height, pixels = shot.capture(hwnd)
            save_cropped(SHOTS / name, width, height, pixels)
            print("capture", name)
    finally:
        shot.kill(process.pid)
        time.sleep(1.2)


def save_cropped(path, width, height, bgra, left=8, top=0, right=8, bottom=8):
    """Sans les bordures invisibles de la fenêtre, qui sortent noires."""
    rows = bytearray()
    for y in range(top, height - bottom):
        row = bytearray(bgra[(y * width + left) * 4:(y * width + width - right) * 4])
        row[0::4], row[2::4] = row[2::4], row[0::4]
        row[3::4] = b"\xff" * (width - left - right)
        rows.append(0)
        rows.extend(row)
    out_w, out_h = width - left - right, height - top - bottom

    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", out_w, out_h, 8, 6, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(bytes(rows), 9)) + chunk(b"IEND", b"")
    path.write_bytes(png)


def main():
    shutil.rmtree(DATA, ignore_errors=True)
    DATA.mkdir(parents=True)
    SHOTS.mkdir(parents=True, exist_ok=True)
    extensions = Path(os.environ["LOCALAPPDATA"]) / "Vela" / "Extensions"
    if extensions.exists():
        shutil.copytree(extensions, DATA / "Extensions")
    (DATA / "session.json").write_text(json.dumps(session(8)), encoding="utf-8")
    # Les captures du README sont en anglais.
    (DATA / "settings.json").write_text(json.dumps({"language": "en"}), encoding="utf-8")
    # Un premier passage ouvre chaque onglet, pour que Vela relève son icône.
    run(None, "select:0;select:1;select:2;select:3;select:4;select:5;select:6;select:8;select:9;select:7", 22)
    run("page.png", "", 7)
    run("sidebar.png", "peek;top", 7)
    run("command-bar.png", "bar;type:vela", 8)
    run("settings.png", "settings", 7)
    run("settings-privacy.png", "settings:privacy", 7)
    shutil.rmtree(DATA, ignore_errors=True)


if __name__ == "__main__":
    main()
