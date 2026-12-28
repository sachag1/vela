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
Then: tabs reordered on each side in turn; sign-out, a change on each side,
sign-in; a page that redirects to a sign-in page after a restart; a real 0.7
client (optional third argument, a build of the v0.7.0 tag with dev-tools)
beside the two; a network cut of 60 s; two full PCs (300 tabs, 2000 bookmarks,
5000 history rows) that must settle to nothing over two idle minutes (requests
and CPU are measured).
Extensions are not covered: installing needs the Chrome Web Store.
"""

import json
import os
import shutil
import socket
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
OTHER = "http://127.0.0.1:8767"  # a second account (second stand-in service), for the account switch
EXE, OUT = Path(sys.argv[1]), Path(sys.argv[2])
V07 = Path(sys.argv[3]) if len(sys.argv) > 3 else Path("C:/vela-wt/v07/target/debug/vela.exe")
started = []
failures = 0


def page(name):
    return f"{SERVICE}/page?{name}"


def call(path, body=None, service=SERVICE):
    data = None if body is None else json.dumps(body).encode()
    request = urllib.request.Request(service + path, data=data, headers={"Content-Type": "application/json"})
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


def cpu_seconds(pid):
    """Processor time used so far by a process (user + kernel), in seconds."""
    import ctypes
    from ctypes import wintypes
    kernel = ctypes.windll.kernel32
    kernel.OpenProcess.restype = wintypes.HANDLE
    handle = kernel.OpenProcess(0x1000, False, pid)
    times = [wintypes.FILETIME() for _ in range(4)]
    kernel.GetProcessTimes(handle, *[ctypes.byref(item) for item in times])
    kernel.CloseHandle(handle)
    return sum((item.dwHighDateTime << 32 | item.dwLowDateTime) / 1e7 for item in times[2:])


extra_mocks = []


def stop():
    for pid in started:
        shot.kill(pid)
    for process in extra_mocks:
        process.kill()
    mock.kill()


class Instance:
    def __init__(self, name, device, exe=None, steps=None):
        self.name, self.device = name, device
        self.exe, self.steps = exe or EXE, steps
        self.service = SERVICE
        self.data = OUT / name
        self.trace = OUT / f"trace-{name}.log"
        self.feed = OUT / f"feed-{name}.txt"
        self.pid = None

    def launch(self, first, steps=None):
        """`first`: a new data folder and a sign-in; otherwise the same folder
        again (the account is still there)."""
        if first:
            shutil.rmtree(self.data, ignore_errors=True)
            self.data.mkdir(parents=True)
        self.trace.unlink(missing_ok=True)
        self.feed.write_text("", encoding="utf-8")
        steps = steps or ((self.steps or f"sign-in-test;live:rename={self.device}") if first else "wait")
        env = dict(os.environ, VELA_DEV_BACKGROUND="1", VELA_MUTE="1", VELA_REGISTRY_TEST="1", VELA_DATA_DIR=str(self.data),
                   VELA_TRACE=str(self.trace), VELA_SYNC_SERVICE=self.service, VELA_DEV_ACTIONS=steps, VELA_DEV_FEED=str(self.feed))
        process = subprocess.Popen([str(self.exe)], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.process, self.pid = process, process.pid
        started.append(self.pid)

    def kill(self):
        shot.kill(self.pid)
        # Started again before this one is gone, the next would take it for
        # open on the same profile and stop at once.
        self.process.wait(30)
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
        "ask": last("ask"),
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
    shown = [tab for tab in tabs if tab["pinned"] and tab["uid"]] + [tab for tab in tabs if not tab["pinned"]]
    instance.act(f"select:{[tab['url'] for tab in shown].index(url)}")


def synced(snap):
    """The tabs the account knows (a bookmark is a pinned tab without a uid)."""
    return [tab for tab in snap["tabs"] if tab["uid"]]


def open_tab(instance, url):
    instance.act("bar", f"type:{url}", "enter")


# Windows lets two stand-in services listen on one port: two runs of this test
# at once would share an account and spoil each other.
for port in (PORT, 8767):
    with socket.socket() as probe:
        if probe.connect_ex(("127.0.0.1", port)) == 0:
            sys.exit(f"port {port} is taken: is this test already running?")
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
    time.sleep(3)
    # (since 0.7.1 an empty space shows an empty page, not the page of the space we left)
    session = json.loads((a.data / "session.json").read_text(encoding="utf-8"))
    check("the empty space stays on screen, with no tab of the other space",
          session["current_space"] == 0 and session["active"] is None,
          {"current_space": session["current_space"], "active": session["active"]})
    a.act("space:1")
    time.sleep(1.5)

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


    # ---- the order of the sidebar, changed on each side in turn ----
    space = tab_of(a.snap(), P3)["space"]

    def order(s):
        return [tab["url"] for tab in s["tabs"] if tab["space"] == space and not tab["pinned"]]

    def drag(instance, url, to):
        s = instance.snap()
        visible = [tab["url"] for tab in s["tabs"] if tab["pinned"] and tab["uid"]] + order(s)
        instance.act(f"drag:{visible.index(url)}:{to}")

    last_one = order(a.snap())[-1]
    drag(a, last_one, "top")
    a.until("A moved a tab to the top", lambda s: order(s)[0] == last_one)
    b.until("the new order reaches B", lambda s: order(s)[:1] == [last_one] and order(s) == order(a.snap()), 60)
    second = order(b.snap())[1]
    drag(b, second, "top")
    b.until("B moved another tab to the top", lambda s: order(s)[0] == second)
    a.until("the order set on B reaches A", lambda s: order(s)[:2] == [second, last_one] and order(s) == order(b.snap()), 60)
    time.sleep(8)
    check("reordering both ways: still the same tabs, same order on both", order(a.snap()) == order(b.snap()), (order(a.snap()), order(b.snap())))

    # ---- sign-out, a change on each side, sign-in ----
    P_OUT, P_LOCAL, P_REMOTE = page("signout"), page("signout-local"), page("signout-remote")
    open_tab(a, P_OUT)
    b.until("B has the tab before signing out", lambda s: P_OUT in s["urls"])
    tabs_before = len(b.snap()["tabs"])
    select_url(b, P_OUT)
    b.act("sign-out")
    time.sleep(4)
    b.act("address", f"type:{P_LOCAL}", "enter")
    select_url(a, P_OUT)
    a.act("address", f"type:{P_REMOTE}", "enter")
    b.until("B navigated its tab while signed out", lambda s: P_LOCAL in s["urls"])
    # (A sends its change after a quiet moment of 1 s, or 5 s at most, then a
    # read: about 6 s. B signs in once the account has it, so that both
    # changes are really made before the sign-in, not at the same instant)
    begun = time.monotonic()
    while P_REMOTE not in stored_urls() and time.monotonic() - begun < 30:
        guard()
        time.sleep(0.2)
    check("A's change reached the account while B was signed out", P_REMOTE in stored_urls(), stored_urls())
    b.act("sign-in-test")
    b.until("signed in again: B keeps what it had", lambda s: P_LOCAL in s["urls"] and len(s["tabs"]) >= tabs_before, 60)
    # (the tab A looks at is never moved by sync: each side may keep its own
    # address; what counts is that both end alike and no address is lost)
    time.sleep(15)
    check("... the account holds B's local address, and no tab was lost on either side",
          P_LOCAL in stored_urls() and len(a.snap()["tabs"]) == len(b.snap()["tabs"]) and P_REMOTE in a.snap()["urls"], (a.snap()["urls"], b.snap()["urls"], stored_urls()))
    check("... nothing of B was replaced by the account's older address", P_LOCAL in b.snap()["urls"] and len(b.snap()["tabs"]) >= tabs_before, b.snap()["urls"])
    # A moves away from that tab: the two PCs must end on the same address,
    # with a bounded number of writes
    writes_before = call("/mock/state")["writes"].get("open", 0)
    other_url = next(url for url in a.snap()["urls"] if url != P_REMOTE)
    select_url(a, other_url)
    converged = lambda s: P_LOCAL in s["urls"] and P_REMOTE not in s["urls"]
    # (a page open on A never changes because of B; A adopts B's address once
    # the page is no longer loaded, here at its next start)
    a.holds("A keeps its page as long as it is open", lambda s: P_REMOTE in s["urls"], 15)
    a.kill()
    a.launch(False)
    a.until("A, started again, ends on B's address with no further change", converged, 60)
    b.holds("... and B keeps it", lambda s: P_LOCAL in s["urls"] and P_REMOTE not in s["urls"], 5)
    time.sleep(10)
    writes_after = call("/mock/state")["writes"].get("open", 0)
    check(f"... with a bounded number of writes of the open tabs ({writes_after - writes_before})", writes_after - writes_before <= 6)

    # ---- a redirect to a sign-in page after a restart is not published ----
    HOME = f"{SERVICE}/hop?home"
    open_tab(a, HOME)
    b.until("B has the page that will redirect", lambda s: HOME in s["urls"])
    b.kill()
    call("/mock/hop", {"on": True})
    b.launch(False)
    b.until("B started again with it", lambda s: HOME in s["urls"], 60)
    select_url(b, HOME)
    b.until("the page, loaded, was sent to a sign-in page", lambda s: any(url.endswith("/page?signin") for url in s["urls"]), 30)
    time.sleep(15)
    check("... which the account did not get", HOME in stored_urls() and not any(url.endswith("?signin") for url in stored_urls()), stored_urls())
    check("... nor A", HOME in a.snap()["urls"] and not any(url.endswith("?signin") for url in a.snap()["urls"]), a.snap()["urls"])
    call("/mock/hop", {"on": False})

    # ---- pinning is not closing ----
    def count(snapshot, url):
        return sum(1 for tab in snapshot["tabs"] if tab["url"] == url)

    P_PIN = page("pin-me")
    b.act("live:pinned-off")
    time.sleep(2)
    open_tab(a, P_PIN)
    b.until("pinned off on B: the new tab arrives", lambda s: count(s, P_PIN) == 1)
    a.until("A has it, active", lambda s: count(s, P_PIN) == 1)
    a.act("pin")
    a.until("A pinned it", lambda s: tab_of(s, P_PIN) is not None and tab_of(s, P_PIN)["pinned"])
    b.holds("... B keeps its tab, once, not pinned (10 s)", lambda s: count(s, P_PIN) == 1 and not tab_of(s, P_PIN)["pinned"], 10)
    check("... and the account still holds it", P_PIN in stored_urls(), stored_urls())
    a.act("pin")
    a.until("A unpinned it", lambda s: tab_of(s, P_PIN) is not None and not tab_of(s, P_PIN)["pinned"])
    b.holds("... B still has it, once (10 s)", lambda s: count(s, P_PIN) == 1 and not tab_of(s, P_PIN)["pinned"], 10)
    check("... A has it once, and the account still holds it", count(a.snap(), P_PIN) == 1 and P_PIN in stored_urls(), stored_urls())
    b.act("live:pinned-on")
    time.sleep(2)
    a.act("pin")
    a.until("pinned on both: A pins it", lambda s: tab_of(s, P_PIN) is not None and tab_of(s, P_PIN)["pinned"])
    b.until("... B has it pinned", lambda s: tab_of(s, P_PIN) is not None and tab_of(s, P_PIN)["pinned"])
    b.holds("... once on B (10 s)", lambda s: count(s, P_PIN) == 1, 10)
    check("... and once on A", count(a.snap(), P_PIN) == 1, a.snap()["urls"])
    a.act("pin")
    b.until("A unpins it: B has it unpinned", lambda s: tab_of(s, P_PIN) is not None and not tab_of(s, P_PIN)["pinned"])
    b.holds("... once on B (10 s)", lambda s: count(s, P_PIN) == 1, 10)
    check("... once on A, and the account still holds it", count(a.snap(), P_PIN) == 1 and P_PIN in stored_urls(), stored_urls())
    a.act("pin")
    b.until("pinned again: B has it pinned, once", lambda s: count(s, P_PIN) == 1 and tab_of(s, P_PIN)["pinned"])
    a.act("pin")
    b.until("... and unpinned again, once", lambda s: count(s, P_PIN) == 1 and not tab_of(s, P_PIN)["pinned"])

    # ---- a page loaded in the background, changed elsewhere ----
    P_BG, P_BG2 = page("background"), page("background-moved")
    open_tab(a, P_BG)
    b.until("the tab arrives on B", lambda s: tab_of(s, P_BG) is not None)
    select_url(b, P_BG)
    b.until("B loaded it", lambda s: tab_of(s, P_BG)["loaded"])
    select_url(b, next(url for url in b.snap()["urls"] if url != P_BG))
    time.sleep(1)
    writes_bg = call("/mock/state")["writes"].get("open", 0)
    select_url(a, P_BG)
    a.act("address", f"type:{P_BG2}", "enter")
    a.until("A navigated it", lambda s: P_BG2 in s["urls"])
    time.sleep(12)
    puts_bg = call("/mock/state")["writes"].get("open", 0) - writes_bg
    check(f"... without a ping-pong: few writes of the open tabs ({puts_bg})", puts_bg <= 3)
    check("... the page of B is untouched", tab_of(b.snap(), P_BG)["loaded"], b.snap()["tabs"])
    select_url(b, P_BG)
    b.holds("... and stays when B opens it", lambda s: P_BG in s["urls"] and P_BG2 not in s["urls"], 8)
    check("... and the account keeps the new address", P_BG2 in stored_urls() and P_BG not in stored_urls(), stored_urls())

    # ---- clearing the history while the service is down ----
    V4 = "https://example.com/cleared-while-down"
    a.act(f"docs:visit={V4}")
    b.until("the visit reaches B", lambda s: V4 in s["history"], 90)
    call("/mock/down", {"seconds": 45})
    clicked = int(time.time())
    a.act("live:clear-history")
    time.sleep(3)
    a.kill()
    a.launch(False)  # (the clearing must survive a restart)
    time.sleep(8)
    check("down: the account still holds the visit", V4 in [row["url"] for row in call("/mock/state")["history"]])
    begun = time.monotonic()
    # (A reopens its visible page when it starts again: that visit is newer than
    # the click, and stays)
    older = lambda: [row for row in call("/mock/state")["history"] if row["last"] < clicked]
    while time.monotonic() - begun < 120 and older():
        guard()
        time.sleep(3)
    check("back: the account was cleared", not older(), older()[:2])
    newer = [(row["url"], row["last"] - clicked) for row in call("/mock/state")["history"]]
    check(f"... only the page A reopened afterwards is there: {newer}", all(url == P_BG2 for url, _ in newer), newer)
    b.until("... and B too", lambda s: V4 not in s["history"], 60)

    # ---- a real 0.7 client beside the two ----
    if V07.exists():
        documents_before = json.dumps({kind: row["data"] for kind, row in call("/mock/state")["documents"].items()}, sort_keys=True)
        a_before = set(a.snap()["urls"])
        P_OLD = page("from-0-7")
        old = Instance("c", "Old PC", V07, f"sign-in-test;live:rename=Old PC;wait;wait;wait;wait;wait;wait;bar;type:{P_OLD};enter;wait;wait;wait;wait;wait;wait;pin")
        old.launch(True)
        begun = time.monotonic()
        while time.monotonic() - begun < 90 and len(call("/mock/state")["devices"]) < 3:
            guard()
            time.sleep(0.5)
        check("0.7 registered next to the two 0.8", len(call("/mock/state")["devices"]) == 3, [d["name"] for d in call("/mock/state")["devices"]])
        begun = time.monotonic()
        while time.monotonic() - begun < 90 and not any(P_OLD in json.dumps(row["data"]) for row in call("/mock/state")["tabs"]):
            guard()
            time.sleep(0.5)
        check("0.7 publishes its open tab as before", any(P_OLD in json.dumps(row["data"]) for row in call("/mock/state")["tabs"]))
        a.until("the tab pinned on 0.7 arrives pinned on A (document sync)", lambda s: tab_of(s, P_OLD) is not None and tab_of(s, P_OLD)["pinned"], 90)
        check("A lost nothing to 0.7", a_before <= set(a.snap()["urls"]), a.snap()["urls"])
        after = {kind: row["data"] for kind, row in call("/mock/state")["documents"].items()}
        check("0.7 erased none of the documents of 0.8", json.loads(documents_before).keys() <= after.keys() and all(
            json.dumps(after[kind], sort_keys=True) == json.dumps(json.loads(documents_before)[kind], sort_keys=True) for kind in ("bookmarks", "settings") if kind in json.loads(documents_before)), list(after))
        old.kill()
    else:
        print("skip  0.7 client not built:", V07, flush=True)

    # ---- the network cut for 60 s, then back ----
    P_CUT_A, P_CUT_B = page("cut-a"), page("cut-b")
    requests_before = call("/mock/state")["requests"]
    call("/mock/down", {"seconds": 60})
    call("/mock/drop", {})
    open_tab(a, P_CUT_A)
    open_tab(b, P_CUT_B)
    time.sleep(62)
    during = call("/mock/state")["requests"] - requests_before
    check(f"during the 60 s cut the two instances made {during} requests (no storm)", during < 200)
    a.until("after the cut A has both tabs", lambda s: P_CUT_A in s["urls"] and P_CUT_B in s["urls"], 120)
    b.until("... and B too", lambda s: P_CUT_A in s["urls"] and P_CUT_B in s["urls"], 120)

    # ---- the same instances with few tabs: the baseline of processor time ----
    cpu_before = [cpu_seconds(a.pid), cpu_seconds(b.pid)]
    for _ in range(12):
        guard()
        time.sleep(5)
    cpu_small = [cpu_seconds(a.pid) - cpu_before[0], cpu_seconds(b.pid) - cpu_before[1]]
    print(f"info  one idle minute with few tabs: {cpu_small[0]:.1f} s / {cpu_small[1]:.1f} s of processor time", flush=True)

    # ---- two full PCs settle to nothing ----
    call("/mock/fill", {"tabs": 300, "bookmarks": 2000, "history": 5000, "space": space})
    begun = time.monotonic()
    while time.monotonic() - begun < 300:
        guard()
        counts = []
        for instance in (a, b):
            s = instance.snap()
            counts.append((len(synced(s)), len(s["bookmarks"]), len(s["history"])))
        if all(c[0] >= 300 and c[1] >= 2000 and c[2] >= 5000 for c in counts):
            break
        time.sleep(3)
    check(f"both PCs are full (tabs, bookmarks, history): {counts}", all(c[0] >= 300 and c[1] >= 2000 and c[2] >= 5000 for c in counts), counts)
    time.sleep(30)
    requests_before, cpu_before = call("/mock/state")["requests"], [cpu_seconds(a.pid), cpu_seconds(b.pid)]
    for _ in range(24):
        guard()
        time.sleep(5)
    requests_idle = call("/mock/state")["requests"] - requests_before
    cpu_idle = [cpu_seconds(a.pid) - cpu_before[0], cpu_seconds(b.pid) - cpu_before[1]]
    check(f"two idle minutes, two full PCs: {requests_idle} requests", requests_idle <= 12)
    # (the window itself costs about the same with few tabs: what counts is
    # that full PCs cost no more than the baseline measured above, per minute)
    check(f"... and {cpu_idle[0]:.1f} s / {cpu_idle[1]:.1f} s of processor time over 2 min (baseline {cpu_small[0]:.1f} s / {cpu_small[1]:.1f} s per min)",
          all(idle / 2 <= small * 1.5 + 0.5 for idle, small in zip(cpu_idle, cpu_small)))

    # ---- the account removes most tabs at once: the question, both answers ----
    call("/mock/fill", {"tabs": 3, "space": space})
    for instance in (a, b):
        instance.until(f"{instance.name}: mass removal asks the user", lambda s: s["ask"] == "mass", 60)
    for instance in (a, b):
        instance.holds(f"... {instance.name} keeps its tabs while the question is open", lambda s: len(synced(s)) >= 300 and s["ask"] == "mass", 8)
    b.act("docs:answer=close")
    b.until("answer 'close here too': B closes them", lambda s: len(synced(s)) <= 20 and len(s["bookmarks"]) >= 2000, 60)
    check("... without writing anything to the account", len(document("open")["data"]) == 3, len(document("open")["data"]))
    a.act("docs:answer=keep")
    a.until("answer 'keep': A keeps its tabs", lambda s: len(synced(s)) >= 300 and s["ask"] == "none", 60)
    begun = time.monotonic()
    while time.monotonic() - begun < 60 and len(document("open")["data"]) < 300:
        time.sleep(2)
    check("... and they are back in the account", len(document("open")["data"]) >= 300, len(document("open")["data"]))

    # ---- another account on the same PC: the question, both answers ----
    def second_service(user, tabs):
        process = subprocess.Popen([sys.executable, str(HERE / "sync_mock.py"), "8767"], env=dict(os.environ, MOCK_USER=user),
                                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        extra_mocks.append(process)
        for _ in range(100):
            try:
                call("/mock/state", service=OTHER)
                break
            except OSError:
                time.sleep(0.1)
        call("/mock/fill", {"tabs": tabs, "space": ""}, service=OTHER)
        return process

    for answer, user in (("all", "22222222-3333-4444-8555-666666666666"), ("keep", "33333333-4444-4555-8666-777777777777")):
        d = Instance(f"d-{answer}", "Third PC")
        d.launch(True)
        begun = time.monotonic()
        while time.monotonic() - begun < 60 and not any(device["name"] == "Third PC" for device in call("/mock/state")["devices"]):
            guard()
            time.sleep(0.5)
        P_JOIN = page(f"join-{answer}")
        open_tab(d, P_JOIN)
        d.until("the third PC has its own tab", lambda s: P_JOIN in s["urls"])
        time.sleep(2)
        d.act("sign-out")
        time.sleep(4)
        d.kill()
        service = second_service(user, 2)
        d.service = OTHER
        d.launch(False, "sign-in-test;live:rename=Third PC")
        d.until(f"[{answer}] another account: the question is asked", lambda s: s["ask"] == "join", 60)
        known = set(d.snap()["urls"])  # (what this PC already had: the first account's tabs too)
        time.sleep(10)
        held = call("/mock/state", service=OTHER)["documents"].get("open")
        check("... nothing of the PC was sent before the answer", not any(P_JOIN == item.get("url") for item in (held or {"data": []})["data"]), held)
        check("... nothing of the account was received", set(d.snap()["urls"]) <= known, sorted(set(d.snap()["urls"]) - known))
        d.act(f"docs:answer={answer}")
        if answer == "all":
            d.until("'add everything': the account's tabs arrive", lambda s: bool(set(s["urls"]) - known), 60)
            begun = time.monotonic()
            while time.monotonic() - begun < 40 and not any(item.get("url") == P_JOIN for item in call("/mock/state", service=OTHER)["documents"]["open"]["data"]):
                time.sleep(2)
            check("... and the PC's tab reached the account", any(item.get("url") == P_JOIN for item in call("/mock/state", service=OTHER)["documents"]["open"]["data"]))
        else:
            d.holds("'keep separate': nothing arrives (15 s)", lambda s: set(s["urls"]) <= known and s["ask"] == "none", 15)
            check("... and nothing is sent", not any(item.get("url") == P_JOIN for item in call("/mock/state", service=OTHER)["documents"]["open"]["data"]))
        d.kill()
        service.kill()
        extra_mocks.remove(service)
        time.sleep(1)

    # ---- addresses that give access never leave this PC ----
    SECRET = "SECRETVALUE"
    leaks = [f"https://example.com/cb?token={SECRET}", f"https://example.com/reset?reset={SECRET}x", f"https://user:{SECRET}y@example.com/private"]
    for leak in leaks:
        a.act(f"docs:visit={leak}")
    open_tab(a, leaks[0])
    a.act(f"docs:visit=https://example.com/fine-after-leaks")
    b.until("an ordinary visit made after them does reach B", lambda s: "https://example.com/fine-after-leaks" in s["history"], 90)
    time.sleep(35)
    everything = json.dumps(call("/mock/state"))
    check("the whole account state holds none of the secret strings", SECRET not in everything, [w for w in ("token=", "reset=", "user:") if w in everything])
    check("... and B holds none of them either", not any(SECRET in url for url in b.snap()["urls"] + list(b.snap()["history"])), list(b.snap()["history"])[:5])

    # ---- nothing of it reads like a leak ----
    marks = [line for line in a.text().splitlines() + b.text().splitlines() if "documents :" in line]
    check("documents were marked, without any address", bool(marks) and not any("example.com" in line or "127.0.0.1" in line for line in marks), marks[:3])
finally:
    stop()
print("FAILED" if failures else "ALL GOOD")
sys.exit(1 if failures else 0)
