"""Stress test of pinning: two Vela instances (dev-tools build) on the stand-in
service, with random delays between the actions and random latency added by the
service to every answer and every signal.

    python bench/pin_stress.py <vela.exe> <output folder> [seed] [cycles] [port]

Each cycle opens a tab on one PC, then plays a few random actions from either
PC (pin / unpin, move to another space, navigate, close), each after a random
wait of 0 to 3 s. Then both PCs must settle on the same state: the tab once
(or gone from both), the same kind, the same space, no other tab lost or
added, and stay so for a few seconds. The seed is printed; on a failure both
states, both stored documents, the last 30 requests and the actions played are
written to the output folder and the test stops.

The helpers (Instance, check, call, ...) are those of all_sync_test.py: its
header is run here as a library, up to the line that starts its scenarios.
"""

import json
import random
import shutil
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
EXE, OUT = sys.argv[1], sys.argv[2]
SEED = int(sys.argv[3]) if len(sys.argv) > 3 else int(time.time()) % 100000
CYCLES = int(sys.argv[4]) if len(sys.argv) > 4 else 60
PORT = int(sys.argv[5]) if len(sys.argv) > 5 else 8766

source = (HERE / "all_sync_test.py").read_text(encoding="utf-8")
source = source[: source.index("mock = subprocess.Popen(")].replace("PORT = 8766", f"PORT = {PORT}")
sys.argv = [sys.argv[0], EXE, OUT]
lib = {"__file__": str(HERE / "all_sync_test.py"), "__name__": "all_sync_lib"}
exec(compile(source, "all_sync_test.py (header)", "exec"), lib)
Instance, call, check, stop = lib["Instance"], lib["call"], lib["check"], lib["stop"]
page, open_tab, tab_of = lib["page"], lib["open_tab"], lib["tab_of"]
OUTDIR = Path(OUT)
rnd = random.Random(SEED)
print(f"seed {SEED}, {CYCLES} cycles, port {PORT}", flush=True)

lib["mock"] = subprocess.Popen([sys.executable, str(HERE / "sync_mock.py"), str(PORT)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
played = []  # what was done, with times, for the failure dump
t0 = time.monotonic()


def note(text):
    played.append(f"{time.monotonic() - t0:8.1f}s {text}")


def dump(a, b, why):
    state = call("/mock/state")
    report = {
        "seed": SEED, "why": why, "played": played[-60:],
        "A": a.snap(), "B": b.snap(),
        "open_document": state["documents"].get("open"), "sync_document": state["sync"],
        "last_requests": state["recent"], "write_orders": state["orders"],
    }
    path = OUTDIR / f"failure-seed{SEED}.json"
    path.write_text(json.dumps(report, indent=1), encoding="utf-8")
    for name in ("a", "b"):
        shutil.copy(OUTDIR / f"trace-{name}.log", OUTDIR / f"failure-seed{SEED}-trace-{name}.log")
    print("FAILED:", why, flush=True)
    print(json.dumps(report, indent=1)[:6000], flush=True)
    print(f"(full report: {path})", flush=True)


def views(a, b):
    return a.snap(), b.snap()


def settled(sa, sb, uid, base):
    """None when both PCs agree, otherwise what differs."""
    ta = [tab for tab in sa["tabs"] if tab["uid"] == uid]
    tb = [tab for tab in sb["tabs"] if tab["uid"] == uid]
    if len(ta) > 1 or len(tb) > 1:
        return f"duplicate (A {len(ta)}, B {len(tb)})"
    if len(ta) != len(tb):
        return f"on one PC only (A {len(ta)}, B {len(tb)})"
    for name, snapshot in (("A", sa), ("B", sb)):
        if len(snapshot["tabs"]) != base + len(ta):
            return f"{name} holds {len(snapshot['tabs'])} tabs, expected {base + len(ta)}"
    if not ta:
        return None
    if ta[0]["pinned"] != tb[0]["pinned"]:
        return f"kind differs (A pinned {ta[0]['pinned']}, B pinned {tb[0]['pinned']})"
    if ta[0]["space"] != tb[0]["space"]:
        return "space differs"
    if not ta[0]["pinned"] and ta[0]["url"] != tb[0]["url"]:
        return "address differs"
    return None


def wait_settled(a, b, uid, base, seconds=90):
    """Waits until the two PCs agree, then checks that it holds for 5 s."""
    begun, why = time.monotonic(), "?"
    while time.monotonic() - begun < seconds:
        sa, sb = views(a, b)
        why = settled(sa, sb, uid, base)
        if why is None:
            time.sleep(5)
            sa, sb = views(a, b)
            why = settled(sa, sb, uid, base)
            if why is None:
                return None, time.monotonic() - begun
            why = "unsettled again: " + why
    return why, time.monotonic() - begun


def pause():
    delay = rnd.uniform(0, 3)
    time.sleep(delay)
    return delay


def main():
    mock = lib["mock"]
    try:
        for _ in range(100):
            try:
                call("/mock/state")
                break
            except OSError:
                time.sleep(0.1)
        a, b = Instance("a", "Desktop"), Instance("b", "Laptop")
        sides = {"A": a, "B": b}
        a.launch(True)
        b.launch(True)
        begun = time.monotonic()
        while time.monotonic() - begun < 60 and len(call("/mock/state")["devices"]) < 2:
            lib["guard"]()
            time.sleep(0.2)
        check("both instances registered", len(call("/mock/state")["devices"]) == 2)
        time.sleep(3)

        # ---- set up: a second space on both, one tab that stays (it keeps the window from emptying) ----
        keeper = page(f"keeper{SEED}")
        open_tab(a, keeper)
        a.until("A has the keeper", lambda s: keeper in s["urls"])
        b.until("B has the keeper", lambda s: keeper in s["urls"])
        home = tab_of(a.snap(), keeper)["space"]
        a.act("space-add")
        time.sleep(2)
        a.act(f"docs:select-uid={tab_of(a.snap(), keeper)['uid']}", "docs:move=1")
        if not b.until("the second space reached B", lambda s: tab_of(s, keeper)["space"] != home, 60):
            return stop_with(a, b, "no second space")
        a.act(f"docs:select-uid={tab_of(a.snap(), keeper)['uid']}", "docs:move=0")
        b.until("keeper back in the first space on B", lambda s: tab_of(s, keeper)["space"] == home, 60)
        a.until("... and on A", lambda s: tab_of(s, keeper)["space"] == home)
        base = len(a.snap()["tabs"])
        away = f"docs:select-uid={tab_of(a.snap(), keeper)['uid']}"  # (the tab being looked at is never closed by sync: look elsewhere)
        call("/mock/latency", {"max": 1.5, "seed": SEED})
        print(f"set up: {base} tabs on each PC, latency up to 1.5 s", flush=True)

        totals = {"toggle": 0, "move": 0, "navigate": 0, "close": 0}
        for cycle in range(1, CYCLES + 1):
            kind = rnd.choices(["toggle", "move", "navigate", "close"], [50, 20, 15, 15])[0]
            totals[kind] += 1
            first = rnd.choice("AB")
            url = page(f"c{SEED}-{cycle}")
            note(f"cycle {cycle} ({kind}): open on {first}")
            open_tab(sides[first], url)
            sides[first].until(f"cycle {cycle}: tab opened on {first}", lambda s: url in s["urls"], 60)
            sides[first].act(away)
            uid = tab_of(sides[first].snap(), url)["uid"]
            peer = sides["B" if first == "A" else "A"]
            if not peer.until(f"cycle {cycle}: tab reached the other PC", lambda s: any(t["uid"] == uid for t in s["tabs"]), 60):
                return dump(a, b, f"cycle {cycle}: opened tab did not arrive")
            pause()

            def play(side, *actions):
                note(f"{side}: {' '.join(actions)}")
                sides[side].act(f"docs:select-uid={uid}", *actions, away)

            navigator = "A"
            steps = rnd.randint(1, 3) if kind != "toggle" else rnd.randint(2, 4)
            for step in range(steps):
                if kind == "toggle" or step == 0:
                    play(rnd.choice("AB"), "pin")
                    pause()
            side = rnd.choice("AB")
            if kind == "move":
                tab = tab_of(sides[side].snap(), url)
                target = 0 if tab and tab["space"] != home else 1
                play(side, f"docs:move={target}")
            elif kind == "navigate":
                # (une adresse changée ici sur un onglet épinglé compte comme un changement d'ici
                # une fois l'onglet désépinglé : le retrait venu d'ailleurs ne l'emporte pas,
                # c'est voulu ; le ménage se fait donc depuis ce côté)
                navigator = side
                play(side, "address", f"type:{page(f'n{SEED}-{cycle}')}", "enter")
            elif kind == "close":
                play(side, "close")

            why, took = wait_settled(a, b, uid, base)
            if why:
                return dump(a, b, f"cycle {cycle} ({kind}): {why} after {took:.0f} s")
            # (a pinned tab that survived its closing is put away, so the next cycle starts clean)
            mine = [t for t in a.snap()["tabs"] if t["uid"] == uid]
            if mine:
                (b if navigator == "B" else a).act(f"docs:select-uid={uid}", *(["pin"] if mine[0]["pinned"] else []), "close", away)
                why, took = wait_settled(a, b, uid, base)
                if why or any(t["uid"] == uid for t in a.snap()["tabs"]):
                    return dump(a, b, f"cycle {cycle} clean-up: {why or 'tab cannot be removed'}")
            check(f"cycle {cycle}/{CYCLES} {kind} settled in {took:.1f} s", True)
            if keeper not in a.snap()["urls"] or keeper not in b.snap()["urls"]:
                return dump(a, b, f"cycle {cycle}: the keeper tab was lost")

        state = call("/mock/state")
        print(f"ALL GOOD seed {SEED}: {CYCLES} cycles {totals}, write orders {state['orders']}", flush=True)
        return True
    finally:
        stop()


def stop_with(a, b, why):
    dump(a, b, why)
    return False


if __name__ == "__main__":
    ok = main()
    sys.exit(0 if ok else 1)
