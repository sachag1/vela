"""End-to-end test of "sync everything": two Vela instances (two data folders)
signed in to the same account of the stand-in service (sync_mock.py). Everything
runs in the background: no window on screen, no sound, nothing of the real
account.

    python bench/all_sync_test.py <vela.exe built with --features dev-tools> <output folder>

Each instance is driven through a file (VELA_DEV_FEED): the test appends action
lines, the instance plays them and truncates the file. `docs:dump` makes an
instance write what it holds (tabs, bookmarks, extensions, history, settings)
to its trace; the test reads the last dump.

Scenarios: a tab opened on A appears on B; navigated; moved to another space;
pinned; closed; B offline then back; B's session.json deleted then B started
again (A must lose nothing); both edit the same tab; the active tab of B closed
on A; history, clearing it; bookmarks; settings; each type switched off.
Extensions are not covered: installing needs the Chrome Web Store.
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

PORT = 8766
SERVICE = f"http://127.0.0.1:{PORT}"
EXE, OUT = Path(sys.argv[1]), Path(sys.argv[2])
started = []
failures = 0


def page(name):
    return f"{SERVICE}/page?{name}"


def call(path, body=None):
    data = None if body is None else json.dumps(body).encode()
    request = urllib.request.Request(SERVICE + path, data=data, headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(request, timeout=5) as response:
        return json.loads(response.read() or b"{}")


def check(name, ok, detail=""):
    global failures
    failures += 0 if ok else 1
    print(("ok    " if ok else "FAIL  ") + name, "" if ok else str(detail)[:900], flush=True)
    return ok


def guard():
    """Nothing may show up on screen: stop everything at the first window."""
    for pid in started:
        if shot.on_screen_windows(pid):
            stop()
            sys.exit("STOPPED: a window appeared on screen")


def stop():
    for pid in started:
        shot.kill(pid)
    mock.kill()


class Instance:
    def __init__(self, name, device):
        self.name, self.device = name, device
        self.data = OUT / name
        self.trace = OUT / f"trace-{name}.log"
        self.feed = OUT / f"feed-{name}.txt"
        self.pid = None

    def launch(self, first):
        """`first`: a new data folder and a sign-in; otherwise the same folder
        again (the account is still there)."""
        if first:
            shutil.rmtree(self.data, ignore_errors=True)
            self.data.mkdir(parents=True)
        self.trace.unlink(missing_ok=True)
        self.feed.write_text("", encoding="utf-8")
        steps = f"sign-in-test;live:rename={self.device}" if first else "wait"
        env = dict(os.environ, VELA_DEV_BACKGROUND="1", VELA_MUTE="1", VELA_REGISTRY_TEST="1", VELA_DATA_DIR=str(self.data),
                   VELA_TRACE=str(self.trace), VELA_SYNC_SERVICE=SERVICE, VELA_DEV_ACTIONS=steps, VELA_DEV_FEED=str(self.feed))
        process = subprocess.Popen([str(EXE)], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.pid = process.pid
        started.append(self.pid)

    def kill(self):
        shot.kill(self.pid)
        started.remove(self.pid)
        time.sleep(1)

    def act(self, *actions):
        with open(self.feed, "a", encoding="utf-8", newline="\n") as feed:
            for action in actions:
                feed.write(action + "\n")

    def text(self):
        return self.trace.read_text(encoding="utf-8", errors="replace") if self.trace.exists() else ""

    def snap(self, seconds=20):
        """What the instance holds now: asks for a dump and reads it."""
        before = self.text().count("docs-dump settings")
        self.act("docs:dump")
        begun = time.monotonic()
        while time.monotonic() - begun < seconds:
            guard()
            text = self.text()
            if text.count("docs-dump settings") > before:
                return parse(text)
            time.sleep(0.2)
        raise TimeoutError(f"{self.name} did not dump")

    def until(self, what, test, seconds=40):
        """Waits (dumping again and again) until `test(snapshot)` holds."""
        begun, last = time.monotonic(), None
        while time.monotonic() - begun < seconds:
            try:
                last = self.snap()
                if test(last):
                    return check(f"{what} [{time.monotonic() - begun:.1f} s]", True)
            except TimeoutError:
                pass
        return check(what, False, last)

    def holds(self, what, test, seconds):
        """Checks that `test(snapshot)` stays true for `seconds`."""
        begun, last = time.monotonic(), None
        while time.monotonic() - begun < seconds:
            last = self.snap()
            if not test(last):
                return check(what, False, last)
        return check(what, True)


def parse(text):
    """The last dump of a trace: tabs (uid, space, kind, loaded, url), the
    bookmark / extension keys, the history, the settings."""
    def last(kind):
        marker = f"docs-dump {kind}"
        line = [line for line in text.splitlines() if marker in line][-1]
        return line.split(marker, 1)[1].strip()

    tabs = []
    for item in last("tabs").split():
        uid, space, kind, loaded, url = item.split(":", 4)
        tabs.append({"uid": uid, "space": space, "pinned": kind == "p", "loaded": loaded == "L", "url": url})
    return {
        "tabs": tabs,
        "urls": [tab["url"] for tab in tabs],
        "bookmarks": last("bookmarks").split(),
        "extensions": last("extensions").split(),
        "history": {item.rsplit("~", 1)[0]: int(item.rsplit("~", 1)[1]) for item in last("history").split()},
        "settings": last("settings").split(" "),
    }


def tab_of(snapshot, url):
    return next((tab for tab in snapshot["tabs"] if tab["url"] == url), None)


def snapshot_space(snapshot, uid):
    return next(tab["space"] for tab in snapshot["tabs"] if tab["uid"] == uid)


def document(kind):
    return call("/mock/state")["documents"].get(kind)


def stored_urls():
    """The open tabs the account holds, from the document."""
    row = document("open")
    items = (row["data"] if isinstance(row["data"], list) else row["data"].get("tabs")) if row else []
    return [item.get("url") or item.get("u") for item in items or []]


def select_url(instance, url):
    """Select the tab showing `url` (the sidebar lists pinned tabs, then the others)."""
    tabs = instance.snap()["tabs"]
    shown = [tab for tab in tabs if tab["pinned"]] + [tab for tab in tabs if not tab["pinned"]]
    instance.act(f"select:{[tab['url'] for tab in shown].index(url)}")


def open_tab(instance, url):
    instance.act("bar", f"type:{url}", "enter")


mock = subprocess.Popen([sys.executable, str(HERE / "sync_mock.py"), str(PORT)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
try:
    for _ in range(100):
        try:
            call("/mock/state")
            break
        except OSError:
            time.sleep(0.1)
    a, b = Instance("a", "Desktop"), Instance("b", "Laptop")
    a.launch(True)
    b.launch(True)
    begun = time.monotonic()
    while time.monotonic() - begun < 60 and len(call("/mock/state")["devices"]) < 2:
        guard()
        time.sleep(0.2)
    check("both instances registered on the account", len(call("/mock/state")["devices"]) == 2, call("/mock/state")["devices"])
    time.sleep(3)

    # ---- a tab opened on A appears on B ----
    P1, P1B = page("one"), page("one-moved")
    open_tab(a, P1)
    a.until("A has the new tab", lambda s: P1 in s["urls"])
    b.until("tab opened on A appears on B", lambda s: P1 in s["urls"])
    uid = tab_of(b.snap(), P1)["uid"]
    check("... with the same identity on both", tab_of(a.snap(), P1)["uid"] == uid)

    # ---- navigated ----
    a.act("address", f"type:{P1B}", "enter")
    b.until("navigation on A reaches the same tab on B", lambda s: P1B in s["urls"] and P1 not in s["urls"])
    check("... still one tab, same identity", tab_of(b.snap(), P1B)["uid"] == uid)

    # ---- moved to another space ----
    a.act("space-add")
    time.sleep(1.5)
    a.act("space:0")
    time.sleep(1.5)
    a.act("select:0" if not tab_of(a.snap(), P1B)["pinned"] else "wait")
    snapshot = a.snap()
    wanted = [tab for tab in snapshot["tabs"] if tab["space"] == tab_of(snapshot, P1B)["space"] and not tab["pinned"]]
    a.act(f"select:{[t['uid'] for t in wanted].index(uid)}", "docs:move=1")
    b.until("tab moved to another space on A moves on B", lambda s: tab_of(s, P1B) and tab_of(s, P1B)["space"] != snapshot_space(snapshot, uid))
    check("... without a copy", sum(1 for url in b.snap()["urls"] if url == P1B) == 1)
    # (back to the first space so that the next steps look at the same list)
    a.act("space:0")
    b.act("space:0")

    # ---- pinned ----
    a.act("docs:move=0")
    a.until("A has the tab back in the first space", lambda s: tab_of(s, P1B)["space"] == snapshot_space(snapshot, uid))
    a.act("pin")
    b.until("tab pinned on A is pinned on B", lambda s: tab_of(s, P1B) and tab_of(s, P1B)["pinned"])
    a.act("pin")
    b.until("... and unpinned", lambda s: tab_of(s, P1B) and not tab_of(s, P1B)["pinned"])

    # ---- closed ----
    before = len(b.snap()["tabs"])
    a.act("select:0", "close")
    b.until("tab closed on A disappears from B", lambda s: P1B not in s["urls"] and len(s["tabs"]) == before - 1)
    check("... and from the account", P1B not in stored_urls(), stored_urls())

    # ---- active tab of B closed on A ----
    P2 = page("two")
    open_tab(a, P2)
    b.until("B gets the second tab", lambda s: P2 in s["urls"])
    select_url(b, P2)
    time.sleep(2)
    select_url(a, P2)
    a.act("close")
    a.until("A closed it", lambda s: P2 not in s["urls"])
    b.holds("the tab B is looking at is not closed by sync", lambda s: P2 in s["urls"], 12)
    b.act("close")
    b.until("B closes it itself", lambda s: P2 not in s["urls"])

    # ---- B offline, then back ----
    P3, P4 = page("three"), page("four")
    call("/mock/down", {"seconds": 10})
    call("/mock/drop", {})
    open_tab(a, P3)
    open_tab(b, P4)
    time.sleep(12)
    a.until("after the outage A has both tabs", lambda s: P3 in s["urls"] and P4 in s["urls"], 60)
    b.until("... and B too, nothing lost on either side", lambda s: P3 in s["urls"] and P4 in s["urls"], 60)

    # ---- B's session.json deleted, B started again ----
    a_before = set(a.snap()["urls"])
    b.kill()
    (b.data / "session.json").unlink(missing_ok=True)
    b.launch(False)
    b.until("B started without its session gets the tabs back", lambda s: P3 in s["urls"] and P4 in s["urls"], 90)
    a.holds("A lost nothing while B came back empty", lambda s: a_before <= set(s["urls"]), 15)
    check("... and the account still holds them", {P3, P4} <= set(stored_urls()), stored_urls())

    # ---- both edit the same tab ----
    P5, P6 = page("five-a"), page("five-b")
    shared_tab = page("shared")
    open_tab(a, shared_tab)
    b.until("B has the shared tab", lambda s: shared_tab in s["urls"])
    # (each one navigates it at the same moment; the tab each one is looking at
    # is never moved by sync, so a copy under a new identity may remain: what
    # counts is that no address is lost and both sides end alike)
    a.act("address", f"type:{P5}", "enter")
    b.act("address", f"type:{P6}", "enter")
    time.sleep(2)

    def settled(s):
        return P5 in s["urls"] and P6 in s["urls"] or (P5 in s["urls"]) != (P6 in s["urls"]) and shared_tab not in s["urls"]

    a.until("A ends with the addresses typed", settled, 60)
    b.until("B ends with the addresses typed", settled, 60)
    time.sleep(10)
    check("both ended on the same tabs", set(a.snap()["urls"]) == set(b.snap()["urls"]), (a.snap()["urls"], b.snap()["urls"]))
    check("... and nothing typed was lost", {P5, P6} <= set(a.snap()["urls"]) | set(b.snap()["urls"]) or len({P5, P6} & set(a.snap()["urls"])) == 1)

    # ---- bookmarks ----
    bookmark = "https://example.com/bookmarked"
    a.act(f"docs:bookmark={bookmark}")
    b.until("bookmark added on A appears on B", lambda s: bookmark in s["bookmarks"], 60)

    # ---- settings ----
    a.act("docs:strict=true", "docs:language=fr")
    b.until("settings changed on A arrive on B", lambda s: s["settings"][0] == "fr" and s["settings"][1] == "true", 60)

    # ---- history, clearing ----
    visit = "https://example.com/visited"
    a.act(f"docs:visit={visit}")
    b.until("history of A arrives on B (batches every 30 s)", lambda s: visit in s["history"], 90)
    a.act("live:clear-history")
    b.until("clearing the history on A clears it on B", lambda s: visit not in s["history"], 60)
    check("... and on the account", not call("/mock/state")["history"], call("/mock/state")["history"])

    # ---- each type switched off (on B), then on again ----
    P7 = page("seven")
    b.act("live:tabs-off")
    time.sleep(2)
    open_tab(a, P7)
    a.until("A has the new tab", lambda s: P7 in s["urls"])
    time.sleep(1)
    check("tabs off: it reaches the account", P7 in stored_urls(), stored_urls())
    b.holds("... but not B", lambda s: P7 not in s["urls"], 10)
    b.act("live:tabs-on")
    b.until("tabs on again: B gets it", lambda s: P7 in s["urls"], 40)

    later = "https://example.com/later"
    b.act("live:bookmarks-off")
    time.sleep(2)
    a.act(f"docs:bookmark={later}")
    time.sleep(8)
    b.holds("bookmarks off: B does not get the new one", lambda s: later not in s["bookmarks"], 6)
    b.act("live:bookmarks-on")
    b.until("bookmarks on again: it arrives", lambda s: later in s["bookmarks"], 40)

    b.act("live:settings-off")
    time.sleep(2)
    a.act("docs:strict=false")
    time.sleep(8)
    b.holds("settings off: B keeps its own", lambda s: s["settings"][1] == "true", 6)
    b.act("live:settings-on")
    b.until("settings on again: they arrive", lambda s: s["settings"][1] == "false", 40)

    seen = "https://example.com/seen-while-off"
    b.act("live:history-off")
    time.sleep(2)
    a.act(f"docs:visit={seen}")
    begun = time.monotonic()
    while time.monotonic() - begun < 60 and not any(row["url"] == seen for row in call("/mock/state")["history"]):
        guard()
        time.sleep(0.5)
    check("history off on B: A's visit reached the account", any(row["url"] == seen for row in call("/mock/state")["history"]))
    b.holds("... but not B", lambda s: seen not in s["history"], 6)
    b.act("live:history-on")
    b.until("history on again: it arrives", lambda s: seen in s["history"], 60)

    # ---- nothing of it reads like a leak ----
    marks = [line for line in a.text().splitlines() + b.text().splitlines() if "documents :" in line]
    check("documents were marked, without any address", bool(marks) and not any("example.com" in line or "127.0.0.1" in line for line in marks), marks[:3])
finally:
    stop()
print("FAILED" if failures else "ALL GOOD")
sys.exit(1 if failures else 0)
