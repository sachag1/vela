"""End-to-end test of the tab names and tab folders: two Vela instances on the
same account of the stand-in service. Same tools as all_sync_test.py.

    python bench/labels_sync_test.py <vela.exe built with --features dev-tools> <output folder> [older vela.exe]

Scenarios: a tab named on A is named on B; the name removed on B; a folder made
on A with its name and color; renamed on B; a tab that leaves it; a pinned tab
keeps its name; both change different things while the service is down; an older
Vela (1.0.2) that knows nothing of names writes to the account and erases none;
a restart, then nothing is sent any more.
"""

from pathlib import Path

source = (Path(__file__).resolve().parent / "all_sync_test.py").read_text(encoding="utf-8")
source = source.split("\nmock = subprocess.Popen(")[0].split('"""', 2)[2].replace("PORT = 8766", "PORT = 8786")
exec(source)  # noqa: S102 (the shared tools: Instance, check, call...)

_parse = parse  # noqa: F821


def parse(text):
    snapshot = _parse(text)
    lines = [line for line in text.splitlines() if "docs-dump labels" in line]
    # (an older Vela does not write this line)
    snapshot["labels"] = json.loads(lines[-1].split("docs-dump labels", 1)[1]) if lines else {}
    return snapshot


def named(snapshot, url):
    return snapshot["labels"].get(url, [None] * 3)[0]


def filed(snapshot, url):
    return tuple(snapshot["labels"].get(url, [None] * 3)[1:])


def stored(url):
    """What the account says of a tab: its name and its folder's."""
    entry = next((item for item in document("open")["data"] if item["url"] == url), {})
    return entry.get("name"), (entry.get("folder") or {}).get("name")


def account_until(what, test, seconds=40):
    begun = time.monotonic()
    while time.monotonic() - begun < seconds:
        if test():
            return check(what, True)
        time.sleep(0.5)
    return check(what, False, document("open"))


mock = subprocess.Popen([sys.executable, str(HERE / "sync_mock.py"), str(PORT)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
try:
    for _ in range(100):
        try:
            call("/mock/state")
            break
        except OSError:
            time.sleep(0.1)
    a, b = Instance("la", "Desktop"), Instance("lb", "Laptop")
    a.launch(True)
    b.launch(True)
    begun = time.monotonic()
    while time.monotonic() - begun < 60 and len(call("/mock/state")["devices"]) < 2:
        guard()
        time.sleep(0.2)
    time.sleep(3)
    one, two, three, four = (page(name) for name in ("l1", "l2", "l3", "l4"))

    # ---- names ----
    for url in (one, two, three):
        open_tab(a, url)
        a.until("A has a page", lambda s: url in s["urls"])
    b.until("B has the three pages", lambda s: {one, two, three} <= set(s["urls"]))
    a.act("tab-rename:Budget 2027")
    b.until("a tab named on A is named on B", lambda s: named(s, three) == "Budget 2027")
    check("... and the others have no name", not named(b.snap(), one) and not named(b.snap(), two))
    select_url(b, three)
    b.act("tab-rename:")
    a.until("the name removed on B is removed on A", lambda s: named(s, three) == "")

    # ---- folders ----
    a.act("folder-new", "folder-name:Voyage", "folder-look:0:green:E734")
    b.until("a folder made on A is on B, name and color", lambda s: filed(s, three) == ("Voyage", "green"))
    b.act("folder-name:Japon")
    a.until("the folder renamed on B is renamed on A, color kept", lambda s: filed(s, three) == ("Japon", "green"))
    check("... and the other tabs are in no folder", filed(a.snap(), one) == ("", ""), a.snap()["labels"])

    # ---- each on its own while the service is down ----
    call("/mock/down", {"seconds": 8})
    call("/mock/drop", {})
    select_url(a, one)
    a.act("tab-rename:Banque")
    b.act("folder-look:0:blue:E734")
    select_url(b, two)
    b.act("tab-rename:Recettes")
    for side in (a, b):
        side.until(f"{side.name}: both offline changes are there", lambda s: named(s, one) == "Banque" and named(s, two) == "Recettes" and filed(s, three) == ("Japon", "blue"), 60)

    # ---- pinned ----
    select_url(a, one)
    a.act("pin")
    b.until("a named tab pinned on A is pinned on B with its name", lambda s: (tab_of(s, one) or {}).get("pinned") and named(s, one) == "Banque")

    # ---- an older Vela on the same account ----
    b.kill()
    if len(sys.argv) > 3:
        old = Instance("lold", "Old", Path(sys.argv[3]))
        old.launch(True)
        old.until("the older Vela receives the tabs", lambda s: {two, three} <= set(s["urls"]), 60)
        open_tab(old, four)
        a.until("a page opened there reaches A", lambda s: four in s["urls"], 60)
        kept = lambda s: named(s, one) == "Banque" and named(s, two) == "Recettes" and filed(s, three) == ("Japon", "blue")  # noqa: E731
        a.holds("A keeps its names and its folder", kept, 8)
        account_until("... and the account has them again", lambda: stored(two)[0] == "Recettes" and stored(three)[1] == "Japon")
        writes = document("open")
        time.sleep(8)
        check("the two do not answer each other for ever", document("open") == writes, (writes, document("open")))
        old.kill()

    # ---- restart ----
    b.launch(False)
    b.until("B, back, still has everything", lambda s: named(s, one) == "Banque" and named(s, two) == "Recettes" and filed(s, three) == ("Japon", "blue"), 60)
    before = document("open")
    time.sleep(8)
    check("nothing more is sent", document("open") == before, (before, document("open")))
    a.act("folder-dissolve")
    b.until("a folder dissolved on A disappears from B", lambda s: filed(s, three) == ("", ""))
finally:
    stop()
print("FAILURES:", failures)
sys.exit(1 if failures else 0)
