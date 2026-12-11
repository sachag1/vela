"""End-to-end test of live sync: two Vela instances (two data folders) signed
in to the same account of the stand-in service (sync_mock.py). Everything runs
in the background: no window on screen, no sound, nothing of the real account.

    python bench/live_test.py <vela.exe built with --features dev-tools> <output folder>

Checks: open tabs published with scroll and media position, "continue here"
restoring both, a shared change (pin, theme) arriving live, a service outage
survived, and a device removed from another one. Leaves screenshots of the
Devices panel and of the command bar in the output folder.
"""

import json
import os
import shutil
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import shot  # noqa: E402

PORT = 8765
SERVICE = f"http://127.0.0.1:{PORT}"
PAGE = f"{SERVICE}/page"
EXE, OUT = Path(sys.argv[1]), Path(sys.argv[2])
started = []
failures = 0


def call(path, body=None):
    data = None if body is None else json.dumps(body).encode()
    request = urllib.request.Request(SERVICE + path, data=data, headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(request, timeout=5) as response:
        return json.loads(response.read() or b"{}")


def script(steps):
    """{step: action} as the list Vela plays, one action per step (about a
    second apart in the background), padded with waits."""
    actions = ["wait"] * (max(steps, default=-1) + 1)
    for step, action in steps.items():
        actions[step] = action
    return ";".join(actions)


def launch(name, steps):
    data = OUT / name
    shutil.rmtree(data, ignore_errors=True)
    data.mkdir(parents=True)
    trace = OUT / f"trace-{name}.log"
    trace.unlink(missing_ok=True)
    env = dict(os.environ, VELA_DEV_BACKGROUND="1", VELA_MUTE="1", VELA_REGISTRY_TEST="1", VELA_DATA_DIR=str(data),
               VELA_TRACE=str(trace), VELA_SYNC_SERVICE=SERVICE, VELA_DEV_ACTIONS=script(steps))
    process = subprocess.Popen([str(EXE)], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    started.append(process.pid)
    return process.pid, data, trace


def guard():
    """Nothing may show up on screen: stop everything at the first window."""
    for pid in started:
        if shot.on_screen_windows(pid):
            stop()
            sys.exit("STOPPED: a window appeared on screen")


def poll(what, test, seconds=45):
    """Waits until `test()` is true; says how long it took."""
    begun = time.monotonic()
    while time.monotonic() - begun < seconds:
        guard()
        try:
            if test():
                check(what, True)
                return time.monotonic() - begun
        except (OSError, ValueError, KeyError):
            pass
        time.sleep(0.1)
    check(what, False, json.dumps(call("/mock/state"))[:1500])
    return None


def said(trace, text, times=1):
    return lambda: trace.read_text(encoding="utf-8", errors="replace").count(text) >= times


def picture(pid, name):
    hwnd = shot.main_window(pid)
    if not hwnd:
        return check(f"window for {name}", False)
    width, height, pixels = shot.capture(hwnd)
    shot.save_png(OUT / name, width, height, pixels)
    print("      picture", OUT / name)


def check(name, ok, detail=""):
    global failures
    failures += 0 if ok else 1
    print(("ok    " if ok else "FAIL  ") + name, "" if ok else detail, flush=True)


def stop():
    for pid in started:
        shot.kill(pid)
    mock.kill()


def tabs_of(device):
    return next((row["data"]["tabs"] for row in call("/mock/state")["tabs"] if row["device_id"] == device), [])


def named(name):
    return next((device["id"] for device in call("/mock/state")["devices"] if device["name"] == name), None)


def tab(device, url):
    return next((tab for tab in tabs_of(device) if tab["url"] == url), {})


def read(data, name):
    return json.loads((data / name).read_text(encoding="utf-8"))


STATE = "direct : état"
mock = subprocess.Popen([sys.executable, str(HERE / "sync_mock.py"), str(PORT)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
try:
    for _ in range(100):
        try:
            call("/mock/state")
            break
        except OSError:
            time.sleep(0.1)
    a, a_data, a_trace = launch("a", {
        0: "sign-in-test", 1: "live:rename=Desktop", 3: "bar", 4: f"type:{PAGE}", 5: "enter",
        # (by then B has continued the first tab)
        50: "bar", 51: f"type:{PAGE}?two", 52: "enter", 54: "pin", 55: "theme:moka",
        # (during the outage)
        61: "bar", 62: f"type:{PAGE}?three", 63: "enter",
        85: "settings:devices", 86: "live:expand", 88: "live:state",
    })
    poll("A registers under its name", lambda: named("Desktop"))
    desktop = named("Desktop")
    poll("A publishes its tab, how far it was read and where the sound is",
         lambda: abs(tab(desktop, PAGE)["scroll"] - 0.6) < 0.05 and tab(desktop, PAGE)["time"] == 42)
    first = tab(desktop, PAGE)
    check("... and nothing but address, title and position", set(first) <= {"id", "space", "url", "title", "pinned", "scroll", "time"}, first)

    b, b_data, b_trace = launch("b", {
        0: "sign-in-test", 1: "live:rename=Laptop", 4: "live:state", 5: "live:continue",
        80: "settings:devices", 81: "live:expand", 83: "live:state",
        87: "live:confirm-remove", 89: "live:state",
        93: "live:panel-off", 94: "bar", 95: "type:long", 97: "live:state",
        101: "live:remove",
    })
    poll("B sees A and its tab", said(b_trace, f"2 appareil(s), onglets [\"{desktop}=1\"]"))
    laptop = named("Laptop")
    poll("B continues A's tab at the same scroll and time",
         lambda: abs(tab(laptop, PAGE)["scroll"] - first["scroll"]) < 0.03 and tab(laptop, PAGE)["time"] == 42)

    poll("A pins a tab and changes the theme", lambda: call("/mock/state")["sync"]["data"]["settings"]["theme"] == "moka", 90)
    took = poll("... B, still running, has both", lambda: read(b_data, "settings.json")["theme"] == "moka"
                and [tab["home"] for tab in read(b_data, "session.json")["tabs"] if tab["kind"] != "normal"] == [f"{PAGE}?two"], 20)
    print(f"      {took:.1f} s after the service had them" if took is not None else "")
    check("... told by the live channel", said(b_trace, "le compte a changé ailleurs", 2)())

    # The service goes away for twelve seconds; A opens a tab meanwhile.
    call("/mock/down", {"seconds": 12})
    call("/mock/drop", {})
    began = time.monotonic()
    while time.monotonic() - began < 11:
        guard()
        time.sleep(0.1)
    check("outage: A's new tab could not be sent yet", len(tabs_of(desktop)) == 2, tabs_of(desktop))
    poll("both come back by themselves", lambda: call("/mock/state")["listeners"] == 2, 60)
    poll("... and what A opened meanwhile is sent", lambda: len(tabs_of(desktop)) == 3, 30)

    call("/mock/seed", {"name": "Living room", "seen_ago": 5400, "tabs": [
        {"id": 1, "space": "", "url": "https://www.netflix.com/watch/81040344", "title": "Netflix", "pinned": False, "scroll": 0, "time": 1834},
        {"id": 2, "space": "", "url": "https://www.youtube.com/watch?v=aqz-KE-bpKQ", "title": "Big Buck Bunny 60fps 4K - YouTube", "pinned": False, "scroll": 0, "time": 312},
        {"id": 3, "space": "", "url": "https://en.wikipedia.org/wiki/Vela_(constellation)", "title": "Vela (constellation) - Wikipedia", "pinned": False, "scroll": 0.47, "time": None},
    ]})

    if poll("A shows its devices", said(a_trace, STATE), 90) is not None:
        picture(a, "devices-a.png")
    if poll("B shows its devices and A's tabs", said(b_trace, STATE, 2), 90) is not None:
        picture(b, "devices-b-tabs.png")
    if poll("B asks before removing A", said(b_trace, STATE, 3), 30) is not None:
        picture(b, "devices-b-remove.png")
    if poll("B's command bar finds a tab of another device", said(b_trace, STATE, 4), 30) is not None:
        picture(b, "bar-other-devices.png")

    poll("B removes A: marked removed, its tabs erased",
         lambda: next(device for device in call("/mock/state")["devices"] if device["id"] == desktop)["revoked_at"] and not tabs_of(desktop), 40)
    poll("A is signed out and says so", lambda: not (a_data / "account.bin").exists() and said(a_trace, "retiré du compte")(), 30)
    poll("A stops listening", lambda: call("/mock/state")["listeners"] == 1, 20)
    time.sleep(1.5)
    picture(a, "removed-a.png")
    picture(b, "after-remove-b.png")
finally:
    stop()
print("FAILED" if failures else "ALL GOOD")
sys.exit(1 if failures else 0)
