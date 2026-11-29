"""Temps de lancement de Vela, en arrière-plan (fenêtre hors écran, sans focus).

Du début du processus à : la fenêtre ouverte, la première page créée, la
première page chargée. Médiane de 7 départs après un départ non compté, sur un
profil déjà existant (le cas de tous les jours), avec une petite page puis avec
la session importée de Zen (YouTube en premier onglet).

  python launch_vela.py
"""

import json
import os
import shutil
import statistics
import subprocess
import time
from pathlib import Path

import bench

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
OUT = HERE / "out"
# (`VELA_EXE` : mesurer un autre exécutable, par exemple une variante de compilation)
EXE = Path(os.environ.get("VELA_EXE") or ROOT / "target" / "release" / "vela.exe")
RUNS = 7


def prepare(name, session):
    data = OUT / f"data-{name}"
    data.mkdir(parents=True, exist_ok=True)
    (data / "session.json").write_text(json.dumps(session), encoding="utf-8")
    return data


def launch(data):
    trace = data / "trace.log"
    trace.unlink(missing_ok=True)
    env = dict(os.environ, VELA_DEV_BACKGROUND="1", VELA_MUTE="1",
               VELA_DATA_DIR=str(data), VELA_TRACE=str(trace))
    process = subprocess.Popen([str(EXE)], env=env, stdout=subprocess.DEVNULL,
                               stderr=subprocess.DEVNULL)
    created = bench.creation_100ns(process.pid)
    window = None
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline and window is None:
        if bench.visible_window(set(bench.process_tree(process.pid))):
            window = (bench.now_100ns() - created) / 10000
        time.sleep(0.001)
    # Attendre le repère « chargée », 8 s au plus.
    deadline = time.monotonic() + 8
    lines = []
    while time.monotonic() < deadline:
        lines = trace.read_text(encoding="utf-8", errors="replace").splitlines() if trace.exists() else []
        if any("chargée" in line for line in lines):
            break
        time.sleep(0.05)
    bench.kill_tree(process.pid)
    time.sleep(1.0)
    return {
        "fenetre_visible": window,
        "gpui_pret": bench.trace_ms(lines, "gpui prêt"),
        "fenetre_ouverte": bench.trace_ms(lines, "fenêtre ouverte"),
        "page_creee": bench.trace_ms(lines, "créée"),
        "page_chargee": bench.trace_ms(lines, "chargée"),
    }


def measure(name, session):
    data = prepare(name, session)
    readings = []
    for index in range(RUNS + 1):
        reading = launch(data)
        if index:
            readings.append(reading)
        time.sleep(2)
    medians = {}
    for key in readings[0]:
        values = [reading[key] for reading in readings if reading[key] is not None]
        medians[key] = round(statistics.median(values)) if values else None
    print(name, json.dumps(medians, ensure_ascii=False), flush=True)
    return {"mediane_ms": medians, "departs": readings}


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    space = [{"id": "s", "name": "Essai"}]
    small = {"spaces": space, "tabs": [{"id": 1, "space": "s", "kind": "normal",
             "title": "Example", "url": "https://example.com/", "home": "https://example.com/"}],
             "active": 1}
    results = {"petite page (example.com)": measure("launch-small", small)}
    imported = json.loads((OUT / "data-test" / "session.json").read_text(encoding="utf-8"))
    for name in ("history.tsv", "bookmarks.tsv"):
        target = OUT / "data-launch-zen"
        target.mkdir(parents=True, exist_ok=True)
        shutil.copy2(OUT / "data-test" / name, target / name)
    if not (OUT / "data-launch-zen" / "icons").exists():
        shutil.copytree(OUT / "data-test" / "icons", OUT / "data-launch-zen" / "icons")
    results["session importée de Zen (YouTube)"] = measure("launch-zen", imported)
    (OUT / "launch-vela.json").write_text(json.dumps(results, indent=2, ensure_ascii=False),
                                          encoding="utf-8")


if __name__ == "__main__":
    main()
