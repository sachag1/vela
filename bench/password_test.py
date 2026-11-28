"""Le moteur propose-t-il d'enregistrer un mot de passe ?

Sert une page de connexion locale, lance le prototype en arrière-plan sur un
profil neuf, envoie le formulaire avec des identifiants factices, puis
photographie toute fenêtre que le moteur a ouverte en plus (son invite
d'enregistrement). Le prototype reste ouvert : son pid et les fenêtres
trouvées sont affichés, pour pouvoir cliquer dans l'invite ensuite.

  python password_test.py vela-wv2
"""

import ctypes
import ctypes.wintypes as wt
import functools
import http.server
import os
import secrets
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

import bench
import shot

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
OUT = HERE / "out"
PORT_SITE = 8765
user32 = shot.user32


class Handler(http.server.SimpleHTTPRequestHandler):
    def do_POST(self):
        # Le formulaire est accepté tel quel : rien n'est lu ni gardé.
        self.send_response(303)
        self.send_header("Location", "/welcome.html")
        self.end_headers()

    def log_message(self, *_args):
        pass


def serve():
    handler = functools.partial(Handler, directory=str(HERE / "site"))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", PORT_SITE), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def top_windows(pids):
    found = []

    def visit(hwnd, _lparam):
        owner = wt.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        if owner.value in pids and user32.IsWindowVisible(hwnd):
            name = ctypes.create_unicode_buffer(64)
            user32.GetClassNameW(hwnd, name, 64)
            title = ctypes.create_unicode_buffer(128)
            user32.GetWindowTextW(hwnd, title, 128)
            rect = wt.RECT()
            user32.GetWindowRect(hwnd, ctypes.byref(rect))
            found.append((hwnd, name.value, title.value,
                          rect.right - rect.left, rect.bottom - rect.top))
        return True

    user32.EnumWindows(shot.WNDENUMPROC(visit), 0)
    return found


def main():
    name = sys.argv[1]
    debug_port = 9351 if name == "vela-wv2" else 9352
    OUT.mkdir(parents=True, exist_ok=True)
    serve()
    profile = tempfile.mkdtemp(prefix=f"vela-pw-{name}-")
    env = dict(os.environ, VELA_DEV_BACKGROUND="1", VELA_MUTE="1", VELA_PROFILE_DIR=profile,
               VELA_DEBUG_PORT=str(debug_port))
    process = subprocess.Popen(
        [str(ROOT / "target" / "release" / f"{name}.exe"),
         f"http://127.0.0.1:{PORT_SITE}/login.html"],
        env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(4)
    before = {w[0] for w in top_windows(set(bench.process_tree(process.pid)))}

    # Identifiants factices, créés pour l'essai ; le mot de passe n'est pas affiché.
    result = subprocess.run(
        ["node", str(HERE / "login.mjs"), str(debug_port), "demo@vela.test",
         secrets.token_urlsafe(12)],
        capture_output=True, text=True, encoding="utf-8", timeout=60)
    print((result.stdout or result.stderr).strip())
    time.sleep(3)

    windows = top_windows(set(bench.process_tree(process.pid)))
    print(f"pid={process.pid} profil={profile}")
    for hwnd, cls, title, width, height in windows:
        new = hwnd not in before
        print(f"  {'NOUVELLE ' if new else '         '}hwnd={hwnd} {cls} « {title} » {width}x{height}")
        if new and width > 40 and height > 40:
            w, h, pixels = shot.capture(hwnd)
            path = OUT / f"password-{name}-{hwnd}.png"
            shot.save_png(path, w, h, pixels)
            print(f"    capture: {path}")
    main_hwnd = shot.main_window(process.pid)
    if main_hwnd:
        w, h, pixels = shot.capture(main_hwnd)
        shot.save_png(OUT / f"password-{name}-main.png", w, h, pixels)
    # Le serveur local s'arrête avec ce script ; le prototype, lui, reste ouvert.


if __name__ == "__main__":
    main()
