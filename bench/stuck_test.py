"""Pages that die or hang: what stays on screen, and does the page come back?
Everything runs in the background: no window on screen, no sound.

    python bench/stuck_test.py <vela.exe built with --features dev-tools> <output folder> [scenario...]

Each scenario opens three tabs of three different sites, breaks something in
the engine of this test instance only (found by its process tree), then looks
at the page shown and at the two others.
"""

import http.server
import json
import os
import shutil
import subprocess
import sys
import threading
import time
from pathlib import Path

import psutil

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shot  # noqa: E402

EXE, OUT = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()
COLORS = {"a": (200, 40, 40), "b": (40, 160, 60), "c": (40, 80, 200)}
PORT = 8799
served = []
failures = 0


class Site(http.server.BaseHTTPRequestHandler):
    """Three plain coloured pages, one per host. /hang starts and then blocks
    its own engine process; /slow sends a first bit and never the rest."""

    def do_GET(self):
        host = self.headers.get("Host", "a")[0]
        served.append((time.monotonic(), host, self.path))
        if self.path.startswith("/favicon"):
            return self.send_error(404)
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        if self.path == "/hang":
            return self.wfile.write(b"<!doctype html><title>hang</title><script>for(;;){}</script>")
        if self.path == "/slow":
            self.wfile.write(b"<!doctype html><title>slow</title><script src='/slower'></script>")
            return
        if self.path.startswith("/once"):
            # Stuck the first time, fine the next: a page cut while loading.
            if sum(path == self.path for _, _, path in served) == 1:
                self.wfile.write(b"<!doctype html><title>once</title><script src='/slower'></script>")
                return
        if self.path == "/slower":
            self.wfile.flush()
            return time.sleep(600)
        red, green, blue = COLORS.get(host, (0, 0, 0))
        self.wfile.write(f"<!doctype html><title>{host}</title><body style='background:rgb({red},{green},{blue})'>{host}".encode())

    def handle(self):
        try:
            super().handle()
        except OSError:
            pass  # the engine was stopped in the middle

    def log_message(self, *_):
        pass


def family(pid, kind):
    """The engine processes of this instance: renderer, gpu-process, or browser."""
    found = []
    for process in psutil.Process(pid).children(recursive=True):
        try:
            line = process.cmdline()
            if process.name().lower() != "msedgewebview2.exe":
                continue
            types = [part[7:] for part in line if part.startswith("--type=")]
            if (types and types[0] == kind) or (not types and kind == "browser"):
                # (an extension has its own renderer: leave it alone)
                if "--extension-process" not in line:
                    found.append(process)
        except psutil.Error:
            pass
    return found


def check(name, ok, detail=""):
    global failures
    failures += 0 if ok else 1
    print(("ok    " if ok else "FAIL  ") + name, "" if ok else detail, flush=True)


def seen(pid, name):
    """The colour in the middle of the window, saved with a picture."""
    width, height, pixels = shot.capture(shot.main_window(pid))
    shot.save_png(OUT / f"{name}.png", width, height, pixels)
    at = (int(height * 0.6) * width + int(width * 0.6)) * 4
    blue, green, red = pixels[at], pixels[at + 1], pixels[at + 2]
    return red, green, blue


def near(color, host):
    return all(abs(one - other) < 12 for one, other in zip(color, COLORS[host]))


def run(name, breaks, sleep=False, path="/"):
    data = OUT / name
    shutil.rmtree(data, ignore_errors=True)
    data.mkdir(parents=True)
    space = "{00000000-0000-0000-0000-000000000001}"
    (data / "settings.json").write_text(json.dumps({"language": "en", "default_prompt": False, "last_version": "99.0.0"}))
    (data / "session.json").write_text(json.dumps({
        "spaces": [{"id": space, "name": "Test"}], "current_space": 0, "active": 1, "next_id": 4, "sidebar_docked": True,
        "tabs": [{"id": n + 1, "space": space, "kind": "normal", "title": host, "url": f"http://{host}.localhost:{PORT}{path if host == ('a' if path.startswith('/once') else 'b') else '/'}",
                  "home": f"http://{host}.localhost:{PORT}/", "icon": None} for n, host in enumerate("abc")],
    }))
    # a, b, c, a ; the break comes at second 16 ; b at 30, c at 40, a at 50
    actions = ["wait"] * 64
    for step, number in {5: 1, 8: 2, 11: 0, 30: 1, 40: 2, 50: 0}.items():
        actions[step] = f"select:{number}"
    env = dict(os.environ, VELA_DEV_BACKGROUND="1", VELA_MUTE="1", VELA_REGISTRY_TEST="1", VELA_DATA_DIR=str(data),
               VELA_DEV_ACTIONS=";".join(actions))
    env["VELA_SLEEP_AFTER"] = "2" if sleep else "9999"
    begun = time.monotonic()
    process = subprocess.Popen([str(EXE)], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def until(second):
        while time.monotonic() - begun < second:
            if shot.on_screen_windows(process.pid):
                shot.kill(process.pid)
                sys.exit("STOPPED: a window appeared on screen")
            time.sleep(0.2)

    def look(second, host, what):
        until(second)
        color = seen(process.pid, f"{name}-{what}")
        check(f"{name}: {what}", near(color, host), f"colour {color}")

    try:
        until(16)
        if path.startswith("/once"):
            until(17)
            seen(process.pid, f"{name}-page a before")
        else:
            look(17, "a", "page a before")
        breaks(process.pid)
        look(28, "a", "page a after")
        if not path.startswith(("/hang", "/slow")):
            look(38, "b", "page b")
        else:
            # (never finished, but a plain background: not a hole on the desktop)
            until(38)
            color = seen(process.pid, f"{name}-page b")
            check(f"{name}: page b is not a hole", color != (0, 0, 0), f"colour {color}")
        look(48, "c", "page c")
        look(58, "a", "page a again")
    finally:
        shot.kill(process.pid)
    log = (data / "vela.log").read_text(encoding="utf-8", errors="replace")
    (OUT / f"{name}.log").write_text(log, encoding="utf-8")
    time.sleep(1)


def killing(kind):
    def breaks(pid):
        targets = family(pid, kind)
        print(f"      stopping {len(targets)} {kind} process(es)")
        for process in targets:
            try:
                process.kill()
            except psutil.Error:
                pass
    return breaks


def twice(kind, gap):
    def breaks(pid):
        killing(kind)(pid)
        time.sleep(gap)
        killing(kind)(pid)
    return breaks


def freezing(pid):
    targets = family(pid, "renderer")
    print(f"      freezing {len(targets)} renderer(s)")
    for process in targets:
        process.suspend()


SCENARIOS = {
    "nothing": (lambda pid: None, False),
    "asleep": (lambda pid: None, True),
    "renderer": (killing("renderer"), False),
    "renderer-asleep": (killing("renderer"), True),
    "gpu": (killing("gpu-process"), False),
    "browser": (killing("browser"), False),
    "browser-loading": (killing("browser"), False, "/once"),
    "browser-twice": (twice("browser", 2), False),
    "browser-starting": (twice("browser", 0.45), False),
    "browser-asleep": (killing("browser"), True),
    "frozen": (freezing, False),
    "hang": (lambda pid: None, False, "/hang"),
    "slow": (lambda pid: None, False, "/slow"),
    "slow-asleep": (lambda pid: None, True, "/slow"),
}

if __name__ == "__main__":
    OUT.mkdir(parents=True, exist_ok=True)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", PORT), Site)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    for wanted in sys.argv[3:] or SCENARIOS:
        run(wanted, *SCENARIOS[wanted])
    print("failures:", failures)
    sys.exit(1 if failures else 0)
