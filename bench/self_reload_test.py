"""No page may load again by itself: counts what a local site really receives
while tabs sleep and wake, settings change and another computer moves a tab.
One instance in the background, on the stand-in service, own data folder.

    python bench/self_reload_test.py <vela.exe built with --features dev-tools> <output folder>
"""

import http.server
import json
import os
import shutil
import subprocess
import sys
import threading
import time
import urllib.request
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import shot  # noqa: E402

PORT, SITE = 8771, 8772
SERVICE, HOME = f"http://127.0.0.1:{PORT}", f"http://127.0.0.1:{SITE}"
EXE, OUT = Path(sys.argv[1]), Path(sys.argv[2])
loads, failures = Counter(), 0
ONCE = "<script>if (!sessionStorage.{0}) {{ sessionStorage.{0} = 1; setTimeout(() => {1}, 1500) }}</script>"
SCRIPTS = {"/again": ONCE.format("again", "location.reload()"), "/same": ONCE.format("same", "location.href = location.href")}


class Site(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/favicon.ico":
            self.send_response(404)
            return self.end_headers()
        loads[self.path] += 1
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        self.wfile.write(f"<title>{self.path}</title><body><p>{self.path}{SCRIPTS.get(self.path, '')}".encode())

    def log_message(self, *_):
        pass


def call(path, body=None):
    data = None if body is None else json.dumps(body).encode()
    request = urllib.request.Request(SERVICE + path, data=data, headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(request, timeout=5) as response:
        return json.loads(response.read() or b"{}")


def wait(test, seconds=20):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        try:
            if test():
                return True
        except OSError:
            pass
        time.sleep(0.2)
    return False


def check(name, ok, detail=""):
    global failures
    failures += 0 if ok else 1
    print(("ok    " if ok else "FAIL  ") + name, "" if ok else str(detail)[:600], flush=True)


def act(*actions):
    with feed.open("a", encoding="utf-8", newline="\n") as out:
        out.writelines(action + "\n" for action in actions)


def text():
    return trace.read_text(encoding="utf-8", errors="replace") if trace.exists() else ""


def tabs():
    """(uid, address) of each tab, as the instance holds them now."""
    before = text().count("docs-dump settings")
    act("docs:dump")
    if not wait(lambda: text().count("docs-dump settings") > before):
        raise TimeoutError("no dump")
    line = [line for line in text().splitlines() if "docs-dump tabs" in line][-1]
    return [(uid, url) for uid, _, _, _, url in (item.split(":", 4) for item in line.split("docs-dump tabs", 1)[1].split())]


def go_to(uid):
    act(f"docs:select-uid={uid}")
    time.sleep(3)


def uid_of(path):
    return next(uid for uid, url in tabs() if url == HOME + path)


def account():
    row = call("/mock/state")["documents"].get("open")
    return row["data"] if row else []


def moved_elsewhere(uid, path):
    """Another computer goes to another page in this tab."""
    data = account()
    for item in data:
        if item["uid"] == uid:
            item["url"] = HOME + path
    call("/mock/document", {"kind": "open", "data": data})
    time.sleep(6)


def open_tab(path):
    act("bar", f"type:{HOME}{path}", "enter")
    if not wait(lambda: loads[path]):
        raise TimeoutError(path)
    time.sleep(1.5)


site = http.server.ThreadingHTTPServer(("127.0.0.1", SITE), Site)
threading.Thread(target=site.serve_forever, daemon=True).start()
data, trace, feed = OUT / "data", OUT / "trace.log", OUT / "feed.txt"
shutil.rmtree(data, ignore_errors=True)
data.mkdir(parents=True)
trace.unlink(missing_ok=True)
feed.write_text("", encoding="utf-8")
(data / "tour.json").write_text('{"state":"skipped","step":"welcome"}', encoding="utf-8")
mock = subprocess.Popen([sys.executable, str(HERE / "sync_mock.py"), str(PORT)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
vela = None
try:
    wait(lambda: call("/mock/state") is not None, 10)
    env = dict(os.environ, VELA_DEV_BACKGROUND="1", VELA_MUTE="1", VELA_REGISTRY_TEST="1", VELA_DATA_DIR=str(data), VELA_SLEEP_AFTER="4",
               VELA_TRACE=str(trace), VELA_SYNC_SERVICE=SERVICE, VELA_DEV_ACTIONS="sign-in-test", VELA_DEV_FEED=str(feed))
    vela = subprocess.Popen([str(EXE)], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    check("on the account", wait(lambda: call("/mock/state")["devices"], 60))
    time.sleep(3)
    for path in ("/a", "/b", "/c"):
        open_tab(path)
    check("the account has the three tabs", wait(lambda: {HOME + "/a", HOME + "/b", HOME + "/c"} <= {item["url"] for item in account()}))
    a, b, c = uid_of("/a"), uid_of("/b"), uid_of("/c")

    # Asleep, then looked at again.
    check("a tab falls asleep", wait(lambda: "en veille (true)" in text(), 90))
    go_to(a), go_to(b), go_to(c)
    check("waking a tab does not load it again", loads["/a"] == loads["/b"] == loads["/c"] == 1, loads)

    # Settings, menus and panels that touch every page.
    act("docs:strict=true", "docs:sleep=false", "docs:sleep=true", "docs:language=en", "docs:strict=false", "theme:light", "theme:dark", "tweaks", "tweaks-close")
    time.sleep(4)
    go_to(a), go_to(c)
    check("settings do not load pages again", loads["/a"] == loads["/b"] == loads["/c"] == 1, loads)

    # Another computer moves a tab that is being looked at, then one left just now.
    moved_elsewhere(c, "/c2")
    check("the page looked at stays when it moves elsewhere", loads["/c2"] == 0, loads)
    go_to(a), go_to(c)
    asleep = text().count("en veille (true)")
    check("... and is still there when coming back at once", loads["/c2"] == 0 and loads["/c"] == 1, loads)
    go_to(a)
    # (versions up to 1.1.3 followed the account after ten minutes: `docs:age`
    # makes them believe it, later ones ignore it)
    act("docs:age")
    time.sleep(6)
    check("asleep in the background", wait(lambda: text().count("en veille (true)") > asleep, 60))
    before = Counter(loads)
    go_to(c)
    check("back on it later, it is still the same page, not loaded again", loads == before and (c, HOME + "/c") in tabs(), loads - before)
    check("... and the account still holds the other computer's page", HOME + "/c2" in [item["url"] for item in account()], account())

    # Two pages side by side: both are in front of the user.
    open_tab("/side")
    check("a fourth tab is in the account", wait(lambda: HOME + "/side" in [item["url"] for item in account()]), account())
    side = uid_of("/side")
    go_to(b)
    act(f"split-with:{[uid for uid, _ in tabs()].index(side)}")
    time.sleep(2)
    act("docs:age")
    moved_elsewhere(side, "/side2")
    check("a companion in sight stays when it moves elsewhere", loads["/side2"] == 0, loads)
    act("split-focus")
    time.sleep(3)
    check("... and does not change page when clicked", loads["/side2"] == 0 and loads["/side"] == 1, loads)

    # A site that loads itself again leaves a trace, without its address.
    open_tab("/again")
    check("a page reloading itself is noted", wait(lambda: "se recharge (la page seule, affichée)" in text() and loads["/again"] == 2), loads)
    open_tab("/same")
    check("... and one opening its own address again", wait(lambda: "ouvre encore la même adresse (la page seule, affichée)" in text() and loads["/same"] == 2), loads)
    noted = [line for line in text().splitlines() if "se recharge" in line or "même adresse" in line]
    print("\n".join(noted), flush=True)
    check("no address in these notes", noted and not any("http" in line or "/again" in line for line in noted), noted)

    # Started again: what the other computer did was not lost.
    time.sleep(5)
    shot.kill(vela.pid)
    time.sleep(3)
    env["VELA_DEV_ACTIONS"] = ""
    feed.write_text("", encoding="utf-8")
    vela = subprocess.Popen([str(EXE)], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(8)
    check("after a restart the tabs are where the other computer left them", wait(lambda: {(c, HOME + "/c2"), (side, HOME + "/side2")} <= set(tabs())), tabs())
    go_to(c)
    check("... and open there", loads["/c2"] == 1 and loads["/c"] == 1, loads)
finally:
    if vela:
        shot.kill(vela.pid)
    mock.kill()
print("ALL GOOD" if not failures else f"{failures} FAILED", flush=True)
os._exit(1 if failures else 0)
