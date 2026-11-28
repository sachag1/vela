"""Essaie la mise à jour de bout en bout, en arrière-plan.

Une copie de Vela, installée dans un dossier temporaire, se croit en version
0.0.9. Elle doit : voir la version publiée sur GitHub, montrer le bouton,
puis, au clic, télécharger, vérifier, se remplacer et redémarrer.

  python update_test.py
"""

import hashlib
import json
import os
import shutil
import subprocess
import tempfile
import time
from pathlib import Path

import shot

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
OUT = HERE / "out"


def running_from(folder):
    """Les processus dont l'exécutable est dans ce dossier (pid, chemin)."""
    script = ("Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -like '"
              + str(folder) + "*' } | ForEach-Object { \"$($_.ProcessId)|$($_.ExecutablePath)\" }")
    result = subprocess.run(["powershell", "-NoProfile", "-Command", script],
                            capture_output=True, text=True)
    return [line.split("|", 1) for line in result.stdout.splitlines() if "|" in line]


def main():
    install = Path(tempfile.mkdtemp(prefix="vela-update-install-"))
    data = Path(tempfile.mkdtemp(prefix="vela-update-data-"))
    shutil.copy2(ROOT / "target" / "release" / "vela.exe", install / "vela.exe")
    before = hashlib.sha256((install / "vela.exe").read_bytes()).hexdigest()
    session = {"spaces": [{"id": "s", "name": "Essai"}], "active": 1, "tabs": [{
        "id": 1, "space": "s", "kind": "normal", "title": "Example",
        "url": "https://example.com/", "home": "https://example.com/"}]}
    (data / "session.json").write_text(json.dumps(session), encoding="utf-8")
    trace = data / "trace.log"
    waits = ";".join(["attendre"] * 14)
    env = dict(os.environ, VELA_DEV_BACKGROUND="1", VELA_MUTE="1", VELA_DATA_DIR=str(data),
               VELA_TRACE=str(trace), VELA_FAKE_VERSION="0.0.9",
               VELA_DEV_ACTIONS=f"peek;{waits};update")
    process = subprocess.Popen([str(install / "vela.exe")], env=env,
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        time.sleep(7)
        hwnd = shot.main_window(process.pid)
        width, height, pixels = shot.capture(hwnd)
        shot.save_png(OUT / "update-button.png", width, height, pixels)
        print("capture : update-button.png")
        # Le clic part vers 8,7 s ; téléchargement, échange, redémarrage.
        time.sleep(22)
        print("--- journal ---")
        print(trace.read_text(encoding="utf-8", errors="replace"))
        print("--- dossier d'installation ---")
        for path in sorted(install.iterdir()):
            digest = hashlib.sha256(path.read_bytes()).hexdigest()
            print(f"{path.name:22} {path.stat().st_size:>10}  sha256 {digest[:16]}…")
        print("avant la mise à jour : sha256", before[:16] + "…")
        alive = running_from(install)
        print("processus relancé :", [pid for pid, _ in alive])
        if shot.on_screen_windows(process.pid):
            print("ATTENTION : fenêtre à l'écran")
    finally:
        for pid, _ in running_from(install):
            shot.kill(int(pid))
        shot.kill(process.pid)


if __name__ == "__main__":
    main()
