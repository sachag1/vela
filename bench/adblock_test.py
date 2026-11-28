"""Vérifie le bloqueur de publicité de Vela, en arrière-plan : une fois avec
uBlock Origin Lite, une fois sans (dossier d'extensions vide), sur des profils
neufs.

  python adblock_test.py
"""

import json
import os
import subprocess
import tempfile
import time
from pathlib import Path

import shot

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
EXE = ROOT / "target" / "release" / "vela.exe"
REAL_EXTENSIONS = Path(os.environ["LOCALAPPDATA"]) / "Vela" / "Extensions"


def run(label, extensions, port):
    data = Path(tempfile.mkdtemp(prefix="vela-adblock-"))
    session = {"spaces": [{"id": "s", "name": "Essai"}], "active": 1, "tabs": [{
        "id": 1, "space": "s", "kind": "normal", "title": "Example",
        "url": "https://example.com/", "home": "https://example.com/"}]}
    (data / "session.json").write_text(json.dumps(session), encoding="utf-8")
    env = dict(os.environ, VELA_DEV_BACKGROUND="1", VELA_MUTE="1", VELA_DATA_DIR=str(data),
               VELA_EXTENSIONS_DIR=str(extensions), VELA_DEBUG_PORT=str(port),
               VELA_TRACE=str(data / "trace.log"))
    process = subprocess.Popen([str(EXE)], env=env, stdout=subprocess.DEVNULL,
                               stderr=subprocess.DEVNULL)
    try:
        # L'extension charge ses listes de règles : lui laisser le temps.
        time.sleep(9)
        result = subprocess.run(["node", str(HERE / os.environ.get("VELA_PROBE", "adblock_probe.mjs")), str(port)],
                                capture_output=True, text=True, encoding="utf-8", timeout=90)
        print(f"== {label} ==")
        print((result.stdout or result.stderr).strip())
        trace = (data / "trace.log").read_text(encoding="utf-8", errors="replace")
        print("\n".join(line for line in trace.splitlines() if "extension" in line.lower()))
    finally:
        shot.kill(process.pid)


def main():
    empty = Path(tempfile.mkdtemp(prefix="vela-no-extensions-"))
    run("avec uBlock Origin Lite", REAL_EXTENSIONS, 9361)
    run("sans bloqueur (témoin)", empty, 9362)


if __name__ == "__main__":
    main()
