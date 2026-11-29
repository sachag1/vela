"""Compare le démarrage de plusieurs exécutables de Vela, hors écran.

  python start_compare.py nom=chemin\\vela.exe [nom=chemin ...]

Pour chacun : 6 départs sur un même profil (le premier n'est pas compté),
médiane du temps jusqu'à « fenêtre ouverte » et jusqu'à la première page
chargée, lus dans le journal de démarrage.
"""

import os
import re
import shutil
import statistics
import subprocess
import sys
import time
from pathlib import Path

from bench import kill_tree

OUT = Path(__file__).resolve().parent / "out"


def run(exe: str, data: Path) -> dict[str, float]:
    env = dict(os.environ, VELA_DATA_DIR=str(data), VELA_DEV_BACKGROUND="1", VELA_MUTE="1")
    process = subprocess.Popen([exe, "https://example.com/"], env=env)
    time.sleep(7)
    kill_tree(process.pid)
    time.sleep(1)
    marks = {}
    for line in (data / "vela.log").read_text(encoding="utf-8", errors="replace").splitlines():
        found = re.match(r"\[\+\s*([\d.]+) ms\] (.*)", line)
        if found:
            marks.setdefault(found.group(2), float(found.group(1)))
    window = marks.get("fenêtre ouverte", 0.0)
    loaded = next((ms for text, ms in marks.items() if text.endswith("chargée")), 0.0)
    return {"fenêtre": window, "page": loaded}


for argument in sys.argv[1:]:
    name, exe = argument.split("=", 1)
    data = OUT / f"start-{name}"
    shutil.rmtree(data, ignore_errors=True)
    data.mkdir(parents=True)
    runs = [run(exe, data) for _ in range(6)][1:]
    print(name, {key: round(statistics.median(r[key] for r in runs)) for key in runs[0]}, "ms", flush=True)
