"""An extension that comes from the account is installed only after a yes, asked
once for each. One instance signed in to the stand-in service (sync_mock.py),
in the background. The accepted extension is really downloaded from the Chrome
Web Store (its signature is checked on the way).

    python bench/extensions_ask_test.py <vela.exe built with --features dev-tools> <output folder>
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
EXE, OUT = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()
DATA, TRACE, FEED = OUT / "data-ext-ask", OUT / "ext-ask.log", OUT / "ext-ask-feed.txt"
WANTED = "eimadpbcbfnmbkopoojfekhnkhdbieeh"  # Dark Reader
REFUSED = "ddkjiahejlhfcafbddmgiahcphecmpfh"  # uBlock Origin Lite
failures = 0
pid = None


def call(path, body=None):
    data = None if body is None else json.dumps(body).encode()
    request = urllib.request.Request(SERVICE + path, data=data, headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(request, timeout=5) as response:
        return json.loads(response.read() or b"{}")


def check(name, ok, detail=""):
    global failures
    failures += not ok
    print(("ok    " if ok else "FAIL  ") + name, "" if ok else str(detail)[:600], flush=True)


def launch(steps):
    global pid
    TRACE.unlink(missing_ok=True)
    FEED.write_text("", encoding="utf-8")
    env = dict(os.environ, VELA_DEV_BACKGROUND="1", VELA_MUTE="1", VELA_REGISTRY_TEST="1", VELA_DATA_DIR=str(DATA),
               VELA_TRACE=str(TRACE), VELA_SYNC_SERVICE=SERVICE, VELA_DEV_ACTIONS=steps, VELA_DEV_FEED=str(FEED))
    pid = subprocess.Popen([str(EXE)], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).pid


def trace():
    return TRACE.read_text(encoding="utf-8", errors="replace") if TRACE.exists() else ""


def ask():
    """The question on screen ("none", "extension"…)."""
    before = trace().count("docs-dump settings")
    with open(FEED, "a", encoding="utf-8", newline="\n") as feed:
        feed.write("docs:dump\n")
    begun = time.monotonic()
    while time.monotonic() - begun < 10:
        text = trace()
        if text.count("docs-dump settings") > before:
            return [line for line in text.splitlines() if "docs-dump ask" in line][-1].split()[-1]
        time.sleep(0.2)
    return "?"


def until(test, seconds=30):
    begun = time.monotonic()
    while time.monotonic() - begun < seconds:
        if test():
            return True
        time.sleep(0.4)
    return False


def answer(value):
    with open(FEED, "a", encoding="utf-8", newline="\n") as feed:
        feed.write(f"docs:answer={value}\n")


def picture(name):
    hwnd = shot.main_window(pid)
    width, height, pixels = shot.capture(hwnd)
    shot.save_png(str(OUT / name), width, height, pixels)


def here(identifier):
    return (DATA / "Extensions" / identifier / "manifest.json").exists()


OUT.mkdir(parents=True, exist_ok=True)
shutil.rmtree(DATA, ignore_errors=True)
DATA.mkdir()
mock = subprocess.Popen([sys.executable, str(HERE / "sync_mock.py"), str(PORT)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
try:
    until(lambda: mock.poll() is None and subprocess.run(["curl", "-s", "-o", os.devnull, SERVICE + "/mock/state"]).returncode == 0, 10)
    call("/mock/document", {"kind": "extensions", "data": [
        {"id": WANTED, "name": "Dark Reader"},
        {"id": REFUSED, "name": "Une extension au nom vraiment très long qui ne tient pas dans le bandeau"},
    ]})
    launch("sign-in-test")
    check("the first extension is asked about", until(lambda: ask() == "extension"), trace()[-600:])
    time.sleep(1)
    picture("ext-ask-1.png")
    time.sleep(3)
    check("nothing is installed before the answer", not here(WANTED) and not here(REFUSED))
    answer("install")
    check("accepted: downloaded, signature checked, installed", until(lambda: here(WANTED), 40), trace()[-600:])
    check("the second one is asked about", until(lambda: ask() == "extension"))
    time.sleep(1)
    picture("ext-ask-2.png")
    answer("decline")
    check("refused: no more question", until(lambda: ask() == "none"))
    time.sleep(3)
    check("the refused one is not installed", not here(REFUSED))
    kept = {item["id"] for item in call("/mock/state")["documents"]["extensions"]["data"]}
    check("the account still holds both", kept == {WANTED, REFUSED}, kept)
    shot.kill(pid)
    time.sleep(1)
    launch("wait")
    until(lambda: ask() != "?", 15)
    time.sleep(6)
    check("not asked again after a restart", ask() == "none")
    check("still not installed", not here(REFUSED) and here(WANTED))
finally:
    if pid:
        shot.kill(pid)
    mock.kill()
print("failures:", failures)
sys.exit(bool(failures))
