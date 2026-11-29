"""Mémoire de Vela avec plusieurs onglets ouverts, avant et après la mise en
veille des onglets qu'on ne regarde plus. Tout se passe hors écran.

  python memory_sleep.py <vela.exe> <nom> [délai de veille en secondes]

Sept sites sont ouverts l'un après l'autre (le dernier reste affiché). La
mémoire privée de Vela et de tous ses processus est relevée une fois les
pages posées, puis une minute et demie plus tard.
"""

import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

from bench import SITES, kill_tree, tree_memory

exe, label = sys.argv[1], sys.argv[2]
sleep_after = sys.argv[3] if len(sys.argv) > 3 else ""
data = Path(__file__).resolve().parent / "out" / f"mem-{label}"
shutil.rmtree(data, ignore_errors=True)
data.mkdir(parents=True)
(data / "settings.json").write_text(json.dumps({"language": "en", "default_prompt": False}), encoding="utf-8")

env = dict(os.environ, VELA_DATA_DIR=str(data), VELA_DEV_BACKGROUND="1", VELA_MUTE="1", VELA_REGISTRY_TEST="1")
if sleep_after:
    env["VELA_SLEEP_AFTER"] = sleep_after

root = subprocess.Popen([exe], env=env)
try:
    time.sleep(8)
    for site in SITES[:7]:
        subprocess.run([exe, site], env=env, timeout=30)   # transmis à la fenêtre ouverte
        time.sleep(4)
    time.sleep(25)
    loaded, detail = tree_memory(root.pid)
    time.sleep(90)
    later, detail_later = tree_memory(root.pid)
    print(f"{label}: onglets posés {loaded} Mo ; 90 s plus tard {later} Mo ; écart {round(later - loaded, 1)} Mo")
    print("  ", detail_later)
    log = (data / "vela.log").read_text(encoding="utf-8", errors="replace")
    print("   pages créées :", log.count("page") and sum("créée" in line for line in log.splitlines()),
          "| mises en veille :", sum("en veille" in line for line in log.splitlines()))
finally:
    kill_tree(root.pid)
