"""La mise à jour sur une connexion lente, en arrière-plan.

Un serveur local sert le programme d'essai, signé par une clé d'essai, au
débit demandé. Une copie de Vela en version 0.0.9 doit le télécharger, se
remplacer et redémarrer, même si cela prend plus d'une minute.

  python slow_update_test.py [Ko/s] [--cut] [--dead]

--cut  : le serveur coupe la première réponse au milieu ; Vela doit reprendre.
--dead : après cette coupure, le serveur n'envoie plus rien ; Vela doit le dire et rester en place.
"""

import hashlib
import http.server
import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
from pathlib import Path

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat

import shot
from update_test import running_from

ROOT = Path(__file__).resolve().parent.parent
OUT = Path(__file__).resolve().parent / "out"
EXE = ROOT / "target" / "release" / "vela.exe"
numbers = [a for a in sys.argv[1:] if a.isdigit()]
RATE = int(numbers[0]) * 1024 if numbers else 500 * 1024
CUT, DEAD = "--cut" in sys.argv, "--dead" in sys.argv

# Un octet de plus : le fichier reçu se distingue de celui qui l'a demandé.
payload = EXE.read_bytes() + b"\0"
request = urllib.request.Request("https://github.com/sachag1/vela/releases/latest", method="HEAD")
version = urllib.request.urlopen(request).geturl().rsplit("/v", 1)[1]
key = Ed25519PrivateKey.generate()
manifest = f"vela-update\nversion={version}\nsha256={hashlib.sha256(payload).hexdigest()}\n"
signature = key.sign(manifest.encode()).hex().encode()
requests = []


class Slow(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path.endswith(".sig"):
            self.send_response(200)
            self.send_header("Content-Length", str(len(signature)))
            self.end_headers()
            self.wfile.write(signature)
            return
        wanted = self.headers.get("Range")
        start = int(wanted.split("=")[1].split("-")[0]) if wanted else 0
        requests.append(start)
        self.send_response(206 if wanted else 200)
        if wanted:
            self.send_header("Content-Range", f"bytes {start}-{len(payload) - 1}/{len(payload)}")
        self.send_header("Content-Length", str(len(payload) - start))
        self.end_headers()
        end = len(payload)
        if (DEAD or CUT) and len(requests) == 1:
            end = len(payload) // 3
        elif DEAD:
            end = start
        try:
            for at in range(start, end, RATE // 10):
                self.wfile.write(payload[at:min(at + RATE // 10, end)])
                time.sleep(0.1)
        except OSError:
            pass
        self.close_connection = True

    def log_message(self, *_):
        pass


def main():
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Slow)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    install = Path(tempfile.mkdtemp(prefix="vela-slow-install-"))
    data = Path(tempfile.mkdtemp(prefix="vela-slow-data-"))
    shutil.copy2(EXE, install / "vela.exe")
    (data / "session.json").write_text(json.dumps({
        "spaces": [{"id": "s", "name": "Essai"}], "active": 1, "tabs": [{
            "id": 1, "space": "s", "kind": "normal", "title": "Example",
            "url": "https://example.com/", "home": "https://example.com/"}]}), encoding="utf-8")
    trace = data / "trace.log"
    env = dict(os.environ, VELA_DEV_BACKGROUND="1", VELA_MUTE="1", VELA_REGISTRY_TEST="1",
               VELA_DATA_DIR=str(data), VELA_TRACE=str(trace), VELA_FAKE_VERSION="0.0.9",
               VELA_UPDATE_KEY=key.public_key().public_bytes(Encoding.Raw, PublicFormat.Raw).hex(),
               VELA_UPDATE_BASE=f"http://127.0.0.1:{server.server_port}",
               VELA_DEV_ACTIONS=f"peek;{';'.join(['attendre'] * 14)};update")
    process = subprocess.Popen([str(install / "vela.exe")], env=env,
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    started, outcome, pictured = time.time(), "rien", False
    try:
        while time.time() - started < len(payload) / RATE + 60:
            time.sleep(0.5)
            text = trace.read_text(encoding="utf-8", errors="replace") if trace.exists() else ""
            if requests and not pictured and time.time() - started > 16:
                pictured = True
                shot.save_png(OUT / "slow-update-progress.png", *shot.capture(shot.main_window(process.pid)))
            if "ECHEC mise" in text:
                outcome = "échec : " + text.split("ECHEC mise à jour : ")[1].splitlines()[0]
                time.sleep(4)
                shot.save_png(OUT / "slow-update-failed.png", *shot.capture(shot.main_window(process.pid)))
                break
            if "installée, redémarrage" in text:
                outcome = "installée"
                break
        print(f"{RATE // 1024} Ko/s, {len(payload) / RATE:.0f} s prévues : {outcome} après {time.time() - started:.0f} s")
        print("demandes (octet de départ) :", requests)
        time.sleep(6)
        replaced = (install / "vela.exe").read_bytes() == payload
        print("programme remplacé :", replaced, "| processus :", [pid for pid, _ in running_from(install)])
        ok = (outcome.startswith("échec") and not replaced) if DEAD else (outcome == "installée" and replaced)
        print("ok" if ok else "FAIL")
    finally:
        for pid, _ in running_from(install):
            shot.kill(int(pid))
        shot.kill(process.pid)


if __name__ == "__main__":
    main()
