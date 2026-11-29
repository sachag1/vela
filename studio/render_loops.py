"""Calcule les deux films du site l'un après l'autre (reprend où il s'était
arrêté : les images déjà faites sont gardées). Journal : out/render.log.

  python render_loops.py
"""
import pathlib
import subprocess
import time

HERE = pathlib.Path(__file__).resolve().parent
BLENDER = r"C:\Program Files\Blender Foundation\Blender 5.2\blender.exe"
FRAMES = 120 + 24   # la boucle, plus les images fondues pour la refermer
log = HERE / "out" / "render.log"

for shot in ("arrival", "departure"):
    folder = HERE / "out" / shot
    folder.mkdir(parents=True, exist_ok=True)
    started = time.time()
    with open(log, "a", encoding="utf-8", errors="replace") as journal:
        journal.write(f"\n=== {shot} : début {time.strftime('%H:%M:%S')}\n")
        journal.flush()
        subprocess.run(
            [BLENDER, "-b", "-P", str(HERE / "scene.py"), "--", "--shot", shot, "--frames", f"1-{FRAMES}",
             "--samples", "128", "--width", "1920", "--height", "1080", "--ocean", "24", "--out", str(folder / "f")],
            stdout=journal, stderr=subprocess.STDOUT)
        journal.write(f"=== {shot} : fin {time.strftime('%H:%M:%S')} ({(time.time() - started) / 60:.0f} min)\n")
