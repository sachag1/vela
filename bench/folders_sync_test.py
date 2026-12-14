"""End-to-end test of the bookmark folders: two Vela instances on the same
account of the stand-in service. Same tools as all_sync_test.py.

    python bench/folders_sync_test.py <vela.exe built with --features dev-tools> <output folder>

Scenarios: a page saved in a new folder on A appears in the same folder on B;
folder renamed, coloured, with an icon; a bookmark moved to another folder;
one removed; a folder dissolved; both PCs change different folders while one is
offline; a restart of both, then nothing moves and nothing is sent any more.
"""

from pathlib import Path

source = (Path(__file__).resolve().parent / "all_sync_test.py").read_text(encoding="utf-8")
source = source.split("\nmock = subprocess.Popen(")[0].split('"""', 2)[2].replace("PORT = 8766", "PORT = 8776")
exec(source)  # noqa: S102 (the shared tools: Instance, check, call...)

_parse = parse  # noqa: F821


def parse(text):
    snapshot = _parse(text)
    line = [line for line in text.splitlines() if "docs-dump folders" in line][-1]
    document = json.loads(line.split("docs-dump folders", 1)[1])
    snapshot["folders"] = document["folders"]
    names = {key: folder["name"] for key, folder in document["folders"].items()}
    snapshot["place"] = {key: names.get(place[0], place[0]) for key, place in document["place"].items()}
    return snapshot


def place_key(url):
    value = 0xCBF29CE484222325
    for byte in url.encode():
        value = ((value ^ byte) * 0x100000001B3) % 2**64
    return f"{value:016x}"


def where(snapshot, url):
    return snapshot["place"].get(place_key(url))


def look(snapshot, name):
    return next(((f["color"], f["icon"]) for f in snapshot["folders"].values() if f["name"] == name), None)


def names(snapshot):
    return sorted(folder["name"] for folder in snapshot["folders"].values())


mock = subprocess.Popen([sys.executable, str(HERE / "sync_mock.py"), str(PORT)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
try:
    for _ in range(100):
        try:
            call("/mock/state")
            break
        except OSError:
            time.sleep(0.1)
    a, b = Instance("fa", "Desktop"), Instance("fb", "Laptop")
    a.launch(True)
    b.launch(True)
    begun = time.monotonic()
    while time.monotonic() - begun < 60 and len(call("/mock/state")["devices"]) < 2:
        guard()
        time.sleep(0.2)
    time.sleep(3)

    one, two, three, four = (f"http://127.0.0.1:{PORT}/page?{name}" for name in ("f1", "f2", "f3", "f4"))

    open_tab(a, one)
    a.until("A has the page", lambda s: one in s["urls"])
    a.act("star-menu", "menu-item:new folder", "folder-name:Recipes")
    a.until("A saved it in a new folder", lambda s: where(s, one) == "Recipes")
    b.until("B has the bookmark in the same folder", lambda s: one in s["bookmarks"] and where(s, one) == "Recipes", 60)

    a.act("folder-look:0:green:E734")
    b.until("color and icon reach B", lambda s: look(s, "Recipes") == ("green", "\ue734"), 60)
    b.act("folder-name:Cooking")
    a.until("a rename on B reaches A, look kept", lambda s: look(s, "Cooking") == ("green", "\ue734"), 60)

    open_tab(b, two)
    b.until("B has the second page", lambda s: two in s["urls"])
    b.act("star-menu", "menu-item:autres")
    a.until("B saves a page in Other bookmarks, A too", lambda s: where(s, two) == "others", 60)
    b.act("star-menu", "menu-item:cooking")
    a.until("moved to the other folder on B, A too", lambda s: where(s, two) == "Cooking", 60)

    b.act("star-menu", "menu-item:remove from bookmarks")
    a.until("removed on B, removed on A", lambda s: two not in s["bookmarks"] and where(s, two) is None, 60)

    # Each on its own side while the service is down.
    call("/mock/down", {"seconds": 12})
    call("/mock/drop", {})
    open_tab(a, three)
    a.until("A, offline, opens a page", lambda s: three in s["urls"])
    a.act("star-menu", "menu-item:cooking")
    open_tab(b, four)
    b.until("B, offline, opens a page", lambda s: four in s["urls"])
    b.act("star-menu", "menu-item:new folder")
    time.sleep(14)
    for side in (a, b):
        side.until(f"{side.name}: both offline changes are there", lambda s: where(s, three) == "Cooking" and four in s["bookmarks"] and where(s, four) not in (None, "Cooking") and where(s, one) == "Cooking", 90)
    check("same folders on both", a.snap()["folders"] == b.snap()["folders"], (a.snap()["folders"], b.snap()["folders"]))
    check("same places on both", a.snap()["place"] == b.snap()["place"], (a.snap()["place"], b.snap()["place"]))

    for side in (a, b):
        side.kill()
    before = document("folders")
    a.launch(False)
    b.launch(False)
    time.sleep(15)
    check("after a restart nothing is sent again", document("folders") == before, (before, document("folders")))
    check("... and both still hold everything", a.snap()["place"] == b.snap()["place"] and len(a.snap()["bookmarks"]) == 3, a.snap()["place"])

    # A loses the file that says where bookmarks are: the account gives it back.
    before = document("folders")["data"]
    a.kill()
    (a.data / "favorites.json").write_text("{ broken", encoding="utf-8")
    a.launch(False)
    a.until("A, with a broken file, gets its folders back", lambda s: where(s, one) == "Cooking" and where(s, three) == "Cooking", 60)
    b.holds("... and B keeps its own", lambda s: where(s, one) == "Cooking" and "Cooking" in names(s), 10)
    check("... and the account lost nothing", document("folders")["data"] == before, (before, document("folders")["data"]))

    a.act("folder-dissolve")
    b.until("a dissolved folder disappears from B", lambda s: "Cooking" not in names(s), 60)
finally:
    stop()
print("FAILURES:", failures)
sys.exit(1 if failures else 0)
