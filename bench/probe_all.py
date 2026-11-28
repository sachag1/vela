"""Lance chaque moteur sur un profil neuf, l'interroge avec probe.mjs, l'arrête.

  python probe_all.py vela-wv2 vela-cef chrome
"""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
OUT = HERE / "out"
CHROME = r"C:\Program Files\Google\Chrome\Application\chrome.exe"
URL = "https://example.com/"


def kill(process, image):
    subprocess.run(["taskkill", "/PID", str(process.pid), "/T", "/F"],
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if image:
        subprocess.run(["taskkill", "/IM", image, "/F"],
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def probe(name, port):
    profile = tempfile.mkdtemp(prefix=f"vela-probe-{name}-")
    if name == "chrome":
        command = [CHROME, f"--user-data-dir={profile}", f"--remote-debugging-port={port}",
                   "--no-first-run", "--no-default-browser-check", "--mute-audio", URL]
        env, image = dict(os.environ), None
    else:
        command = [str(ROOT / "target" / "release" / f"{name}.exe"), URL]
        env = dict(os.environ, VELA_PROFILE_DIR=profile, VELA_DEBUG_PORT=str(port), VELA_MUTE="1")
        image = f"{name}.exe"
    process = subprocess.Popen(command, env=env, stdout=subprocess.DEVNULL,
                               stderr=subprocess.DEVNULL)
    try:
        time.sleep(4)
        result = subprocess.run(["node", str(HERE / "probe.mjs"), str(port)],
                                capture_output=True, text=True, encoding="utf-8", timeout=90)
        if result.returncode != 0:
            return {"erreur": (result.stderr or result.stdout).strip()[:600]}
        return json.loads(result.stdout)
    finally:
        kill(process, image)
        time.sleep(1)
        shutil.rmtree(profile, ignore_errors=True)


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    results = {}
    for index, name in enumerate(sys.argv[1:]):
        results[name] = probe(name, 9341 + index)
        print(f"== {name} ==")
        print(json.dumps(results[name], indent=2, ensure_ascii=False))
    (OUT / "probe.json").write_text(json.dumps(results, indent=2, ensure_ascii=False),
                                    encoding="utf-8")


if __name__ == "__main__":
    main()
