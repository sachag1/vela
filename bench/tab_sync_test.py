"""A page opened on one computer must reach the other and stay: two Vela
instances on the stand-in service, in the background, nothing of the real
account.

    python bench/tab_sync_test.py <vela.exe built with --features dev-tools> <output folder>

Checks an address asked for right after opening a tab received from the account,
a write overtaken by another computer's, writes lost while the service is down,
and that a page's own redirection is still not published as a change.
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

PORT = 8768
SERVICE = f"http://127.0.0.1:{PORT}"
EXE, OUT = Path(sys.argv[1]), Path(sys.argv[2])
started, failures = [], 0


def call(path, body=None):
    data = None if body is None else json.dumps(body).encode()
    request = urllib.request.Request(SERVICE + path, data=data, headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(request, timeout=5) as response:
        return json.loads(response.read() or b"{}")


def page(name):
    return f"{SERVICE}/page?{name}"


def check(name, ok, detail=""):
    global failures
    failures += 0 if ok else 1
    print(("ok    " if ok else "FAIL  ") + name, "" if ok else str(detail)[:600], flush=True)
    return ok


class Instance:
    def __init__(self, name):
        self.data, self.trace, self.feed = OUT / name, OUT / f"trace-{name}.log", OUT / f"feed-{name}.txt"
        shutil.rmtree(self.data, ignore_errors=True)
        self.data.mkdir(parents=True)
        self.trace.unlink(missing_ok=True)
        self.feed.write_text("", encoding="utf-8")
        env = dict(os.environ, VELA_DEV_BACKGROUND="1", VELA_MUTE="1", VELA_REGISTRY_TEST="1", VELA_DATA_DIR=str(self.data),
                   VELA_TRACE=str(self.trace), VELA_SYNC_SERVICE=SERVICE, VELA_DEV_ACTIONS=f"sign-in-test;live:rename={name}",
                   VELA_DEV_FEED=str(self.feed))
        started.append(subprocess.Popen([str(EXE)], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).pid)

    def act(self, *actions):
        with open(self.feed, "a", encoding="utf-8", newline="\n") as feed:
            feed.writelines(action + "\n" for action in actions)

    def text(self):
        return self.trace.read_text(encoding="utf-8", errors="replace") if self.trace.exists() else ""

    def tabs(self):
        """(uid, pinned, address) of each tab, as the instance holds them now."""
        before = self.text().count("docs-dump settings")
        self.act("docs:dump")
        end = time.monotonic() + 20
        while time.monotonic() < end:
            for pid in started:
                if shot.on_screen_windows(pid):
                    sys.exit("STOPPED: a window appeared on screen")
            text = self.text()
            if text.count("docs-dump settings") > before:
                line = [line for line in text.splitlines() if "docs-dump tabs" in line][-1]
                items = [item.split(":", 4) for item in line.split("docs-dump tabs", 1)[1].split()]
                return [(uid, kind == "p", url) for uid, _, kind, _, url in items]
            time.sleep(0.1)
        raise TimeoutError("no dump")

    def urls(self):
        return [url for _, _, url in self.tabs()]

    def select(self, url):
        tabs = self.tabs()
        listed = [tab for tab in tabs if tab[1] and tab[0]] + [tab for tab in tabs if not tab[1]]
        self.act(f"select:{[tab[2] for tab in listed].index(url)}")

    def go(self, url):
        self.act("address", f"type:{url}", "enter")


def wait(test, seconds=20):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if test():
            return True
        time.sleep(0.2)
    return False


def account():
    row = call("/mock/state")["documents"].get("open")
    return [item["url"] for item in row["data"]] if row else []


def elsewhere(url):
    """A third computer adds a tab: both instances receive it, neither has opened it
    (a page open here never changes because of another computer, on purpose)."""
    tabs = call("/mock/state")["documents"]["open"]["data"]
    tabs.append(dict(tabs[0], uid=f"elsewhere{len(tabs)}", url=url))
    call("/mock/document", {"kind": "open", "data": tabs})
    return wait(lambda: url in a.urls() and url in b.urls())


def settled(what, url, old, seconds=20):
    """`url` is on both computers and in the account, and `old` does not come back."""
    reached = wait(lambda: url in b.urls() and url in account(), seconds)
    time.sleep(4)
    now = {"a": a.urls(), "b": b.urls(), "account": account()}
    check(what, reached and all(url in urls and old not in urls for urls in now.values()), now)


mock = subprocess.Popen([sys.executable, str(HERE / "sync_mock.py"), str(PORT)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
try:
    def up():
        try:
            return call("/mock/state")
        except OSError:
            return None

    wait(up, 10)
    a, b = Instance("a"), Instance("b")
    check("both instances on the account", wait(lambda: len(call("/mock/state")["devices"]) == 2, 60))
    time.sleep(3)

    b.act("bar", f"type:{page('zero')}", "enter")
    check("a tab opened on B is received by A", wait(lambda: page("zero") in a.urls() and page("zero") in account()))

    # A opens a tab it has just received and goes elsewhere at once.
    check("tab received by both", elsewhere(page("one")))
    a.select(page("one"))
    time.sleep(2)
    a.go(page("two"))
    settled("an address asked for just after opening a received tab stays, and reaches B", page("two"), page("one"))
    time.sleep(8)  # (past the ten seconds of grace, whatever happened)

    # Another computer writes just before A.
    check("second tab received by both", elsewhere(page("three")))
    a.select(page("three"))
    time.sleep(12)
    call("/mock/overtake", {"kind": "open"})
    a.go(page("four"))
    settled("a write overtaken by another computer is sent again", page("four"), page("three"))

    # The service does not answer while A sends.
    call("/mock/down", {"seconds": 8})
    a.go(page("five"))
    time.sleep(9)
    settled("a write lost while the service is down is sent again", page("five"), page("four"), 40)

    # A page of the account that redirects by itself (a sign-in page here).
    home = f"{SERVICE}/hop?home"
    check("third tab received by both", elsewhere(home))
    call("/mock/hop", {"on": True})
    a.select(home)
    check("A is redirected", wait(lambda: page("signin") in a.urls(), 10), a.urls())
    time.sleep(6)
    check("... and that is not published", home in account() and home in b.urls() and page("signin") not in account(), account())
finally:
    for pid in started:
        shot.kill(pid)
    mock.kill()
print("ALL GOOD" if not failures else f"{failures} FAILED")
sys.exit(1 if failures else 0)
