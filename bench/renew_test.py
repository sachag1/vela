"""The sign-in must outlive what can happen while its token is renewed: two
Vela instances on the stand-in service, whose tokens last LIFE seconds instead
of an hour. In the background: no window on screen, nothing of the real account.

    python bench/renew_test.py <vela.exe built with --features dev-tools> <output folder>

Checks: plain renewals (and how many tokens the realtime link is given),
account.bin held by another program during a renewal, a renewed token that
cannot be written for a while, changes still arriving live afterwards, and a
session really over, which must sign this computer out and say why in the log.
"""

import ctypes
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

PORT, LIFE = 8767, 100  # (renewed 90 s before the end: every 10 s)
SERVICE = f"http://127.0.0.1:{PORT}"
EXE, OUT = Path(sys.argv[1]), Path(sys.argv[2])
started, failures = [], 0
kernel = ctypes.WinDLL("kernel32", use_last_error=True)
kernel.CreateFileW.restype = ctypes.c_void_p
kernel.CloseHandle.argtypes = [ctypes.c_void_p]


def call(path, body=None):
    data = None if body is None else json.dumps(body).encode()
    request = urllib.request.Request(SERVICE + path, data=data, headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(request, timeout=5) as response:
        return json.loads(response.read() or b"{}")


def hold(file, share, create=False):
    """Opens a file the way an antivirus or a backup would: others get only `share`."""
    handle = kernel.CreateFileW(str(file), 0x80000000, share, None, 4 if create else 3, 0, None)
    if handle in (None, ctypes.c_void_p(-1).value):
        raise OSError(ctypes.get_last_error(), str(file))
    return handle


def launch(name, actions):
    data = OUT / name
    shutil.rmtree(data, ignore_errors=True)
    data.mkdir(parents=True)
    trace = OUT / f"trace-{name}.log"
    trace.unlink(missing_ok=True)
    env = dict(os.environ, VELA_DEV_BACKGROUND="1", VELA_MUTE="1", VELA_REGISTRY_TEST="1", VELA_DATA_DIR=str(data),
               VELA_TRACE=str(trace), VELA_SYNC_SERVICE=SERVICE, VELA_DEV_ACTIONS=actions)
    started.append(subprocess.Popen([str(EXE)], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).pid)
    return data, trace


def check(name, ok, detail=""):
    global failures
    failures += 0 if ok else 1
    print(("ok    " if ok else "FAIL  ") + name, "" if ok else detail, flush=True)
    return ok


def wait(test, seconds):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        for pid in started:
            if shot.on_screen_windows(pid):
                sys.exit("STOPPED: a window appeared on screen")
        try:
            if test():
                return True
        except (OSError, ValueError, KeyError, StopIteration):
            pass
        time.sleep(0.05)
    return False


def state():
    return call("/mock/state")


def session_of(name):
    return next(device["session_id"] for device in state()["devices"] if device["name"] == name)


def renewed(session):
    return state()["renewals"].get(session, 0)


def text(trace):
    return trace.read_text(encoding="utf-8", errors="replace")


mock = subprocess.Popen([sys.executable, str(HERE / "sync_mock.py"), str(PORT)], env=dict(os.environ, VELA_MOCK_LIFE=str(LIFE)),
                        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
try:
    wait(lambda: state() is not None, 10)
    a, a_trace = launch("a", "sign-in-test;live:rename=Desktop")
    b, b_trace = launch("b", "sign-in-test;live:rename=Laptop;" + "wait;" * 58 + "theme:moka")
    check("both are linked", wait(lambda: session_of("Desktop") and session_of("Laptop") and state()["listeners"] == 2, 30), state()["devices"])
    one, two = session_of("Desktop"), session_of("Laptop")
    account = a / "account.bin"

    check("two plain renewals", wait(lambda: renewed(one) >= 2, 30), state()["renewals"])
    now = state()
    total = sum(now["renewals"].values())
    check(f"the live link is given each token once ({now['tokens_told']} for {total} renewals)", now["tokens_told"] <= total + 1)

    # Another program holds account.bin, readable by nobody, past a renewal.
    before = renewed(one)
    handle = None

    def take():
        global handle
        handle = hold(account, 0)
        return True

    check("account.bin held by another program", wait(take, 5))
    time.sleep(13)
    kernel.CloseHandle(handle)
    check("... the sign-in is still there", wait(account.exists, 1), text(a_trace)[-600:])
    check("... and is renewed again", wait(lambda: renewed(one) > before, 15), state()["renewals"])

    # account.bin can be read but not replaced: the renewed token has nowhere to go.
    before = renewed(one)
    check("account.bin kept from being replaced", wait(lambda: globals().update(handle=hold(account, 1)) or True, 5))
    check("... a renewal happens meanwhile", wait(lambda: renewed(one) > before, 25), state()["renewals"])
    time.sleep(1)
    kernel.CloseHandle(handle)
    middle = renewed(one)
    check("... the next one is accepted too", wait(lambda: renewed(one) > middle + 1, 30), text(a_trace)[-600:])
    check("... and the sign-in is still there", account.exists())

    shared = lambda: json.loads((a / "settings.json").read_text(encoding="utf-8"))["theme"] == "moka"  # noqa: E731
    check("a change made on the other computer still arrives", wait(shared, 60), text(a_trace)[-600:])
    check("nobody was signed out", (b / "account.bin").exists() and "compte oublié" not in text(a_trace) + text(b_trace))

    # The session really is over: this computer must say so and stop.
    call("/mock/close", {"session": two})
    check("a session over signs out", wait(lambda: not (b / "account.bin").exists(), 25), text(b_trace)[-600:])
    check("... and the log says why", wait(lambda: "compte oublié" in text(b_trace), 3), text(b_trace)[-600:])
    check("... without a token in the log", "refresh-" not in text(a_trace) + text(b_trace) and "access-" not in text(a_trace) + text(b_trace))
finally:
    for pid in started:
        shot.kill(pid)
    mock.kill()
print("ALL GOOD" if not failures else f"{failures} FAILED")
sys.exit(1 if failures else 0)
