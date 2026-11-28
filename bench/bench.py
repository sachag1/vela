"""Banc de mesure de Vela sur Windows, calqué sur scripts/bench.py d'Orbit.

  python bench.py launch  vela-wv2 vela-cef chrome edge zen
  python bench.py memory  vela-wv2 vela-cef chrome edge zen

- launch : du début du processus (heure de création notée par Windows) à sa
  première fenêtre visible à l'écran. Médiane de 7 départs, après un départ
  non compté. Départs rapprochés, donc « à chaud », comme chez Orbit.
- memory : mémoire privée (celle du Gestionnaire des tâches) du processus et
  de tous ceux qu'il a lancés, avec une petite page ouverte après 20 s, puis
  avec les dix sites d'Orbit après 45 s.

Chaque navigateur démarre sur un profil neuf, créé pour le départ et supprimé
après. Bibliothèque standard de Python seulement.
"""

import ctypes
import ctypes.wintypes as wt
import json
import os
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from datetime import date
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "bench" / "out"

SITES = [
    "https://en.wikipedia.org/wiki/Orbit",
    "https://doc.rust-lang.org/book/ch04-01-what-is-ownership.html",
    "https://www.gpui.rs/",
    "https://docs.astro.build/en/getting-started/",
    "https://practicaltypography.com/",
    "https://xkcd.com/",
    "https://lobste.rs/",
    "https://stripe.press/",
    "https://vite.dev/",
    "https://css-tricks.com/snippets/css/complete-guide-grid/",
]
REST = "https://example.com/"
LAUNCH_RUNS = 7
SETTLE_ONE = 20
SETTLE_TEN = 45
BETWEEN_STARTS = 3

user32 = ctypes.WinDLL("user32", use_last_error=True)
kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
psapi = ctypes.WinDLL("psapi", use_last_error=True)
dwmapi = ctypes.WinDLL("dwmapi", use_last_error=True)

TH32CS_SNAPPROCESS = 0x2
PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
DWMWA_CLOAKED = 14
INVALID_HANDLE = wt.HANDLE(-1).value

kernel32.OpenProcess.restype = wt.HANDLE
kernel32.OpenProcess.argtypes = [wt.DWORD, wt.BOOL, wt.DWORD]
kernel32.CreateToolhelp32Snapshot.restype = wt.HANDLE
kernel32.CreateToolhelp32Snapshot.argtypes = [wt.DWORD, wt.DWORD]
kernel32.CloseHandle.argtypes = [wt.HANDLE]
kernel32.GetSystemTimePreciseAsFileTime.argtypes = [ctypes.POINTER(wt.FILETIME)]
kernel32.GetProcessTimes.argtypes = [wt.HANDLE] + [ctypes.POINTER(wt.FILETIME)] * 4


class PROCESSENTRY32W(ctypes.Structure):
    _fields_ = [
        ("dwSize", wt.DWORD),
        ("cntUsage", wt.DWORD),
        ("th32ProcessID", wt.DWORD),
        ("th32DefaultHeapID", ctypes.c_size_t),
        ("th32ModuleID", wt.DWORD),
        ("cntThreads", wt.DWORD),
        ("th32ParentProcessID", wt.DWORD),
        ("pcPriClassBase", wt.LONG),
        ("dwFlags", wt.DWORD),
        ("szExeFile", wt.WCHAR * 260),
    ]


class PROCESS_MEMORY_COUNTERS_EX2(ctypes.Structure):
    _fields_ = [
        ("cb", wt.DWORD),
        ("PageFaultCount", wt.DWORD),
        ("PeakWorkingSetSize", ctypes.c_size_t),
        ("WorkingSetSize", ctypes.c_size_t),
        ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
        ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
        ("PagefileUsage", ctypes.c_size_t),
        ("PeakPagefileUsage", ctypes.c_size_t),
        ("PrivateUsage", ctypes.c_size_t),
        ("PrivateWorkingSetSize", ctypes.c_size_t),
        ("SharedCommitUsage", ctypes.c_ulonglong),
    ]


psapi.GetProcessMemoryInfo.argtypes = [
    wt.HANDLE,
    ctypes.POINTER(PROCESS_MEMORY_COUNTERS_EX2),
    wt.DWORD,
]


def filetime_value(ft):
    return (ft.dwHighDateTime << 32) | ft.dwLowDateTime


def now_100ns():
    ft = wt.FILETIME()
    kernel32.GetSystemTimePreciseAsFileTime(ctypes.byref(ft))
    return filetime_value(ft)


def creation_100ns(pid):
    handle = kernel32.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, False, pid)
    if not handle:
        return None
    try:
        created, exited, kernel, user = (wt.FILETIME() for _ in range(4))
        ok = kernel32.GetProcessTimes(
            handle,
            ctypes.byref(created),
            ctypes.byref(exited),
            ctypes.byref(kernel),
            ctypes.byref(user),
        )
        return filetime_value(created) if ok else None
    finally:
        kernel32.CloseHandle(handle)


def process_table():
    """pid -> (pid du parent, nom de l'exécutable)."""
    snapshot = kernel32.CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
    table = {}
    if snapshot == INVALID_HANDLE:
        return table
    try:
        entry = PROCESSENTRY32W()
        entry.dwSize = ctypes.sizeof(entry)
        more = kernel32.Process32FirstW(snapshot, ctypes.byref(entry))
        while more:
            table[entry.th32ProcessID] = (entry.th32ParentProcessID, entry.szExeFile)
            more = kernel32.Process32NextW(snapshot, ctypes.byref(entry))
    finally:
        kernel32.CloseHandle(snapshot)
    return table


def process_tree(root):
    """Le processus et tous ses descendants encore en vie."""
    table = process_table()
    children = {}
    for pid, (parent, _name) in table.items():
        children.setdefault(parent, []).append(pid)
    tree, todo = set(), [root]
    while todo:
        pid = todo.pop()
        if pid in tree:
            continue
        tree.add(pid)
        todo.extend(children.get(pid, []))
    return {pid: table[pid][1] for pid in tree if pid in table}


WNDENUMPROC = ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)


def visible_window(pids):
    """Une fenêtre de premier niveau, visible et de taille réelle, d'un de ces processus."""
    found = []

    def visit(hwnd, _lparam):
        if not user32.IsWindowVisible(hwnd):
            return True
        pid = wt.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
        if pid.value not in pids:
            return True
        rect = wt.RECT()
        user32.GetWindowRect(hwnd, ctypes.byref(rect))
        if rect.right - rect.left < 300 or rect.bottom - rect.top < 200:
            return True
        cloaked = wt.DWORD()
        dwmapi.DwmGetWindowAttribute(
            hwnd, DWMWA_CLOAKED, ctypes.byref(cloaked), ctypes.sizeof(cloaked)
        )
        if cloaked.value:
            return True
        found.append(hwnd)
        return False

    user32.EnumWindows(WNDENUMPROC(visit), 0)
    return found[0] if found else None


def private_working_set(pid):
    handle = kernel32.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, False, pid)
    if not handle:
        return 0
    try:
        counters = PROCESS_MEMORY_COUNTERS_EX2()
        counters.cb = ctypes.sizeof(counters)
        if psapi.GetProcessMemoryInfo(handle, ctypes.byref(counters), counters.cb):
            return counters.PrivateWorkingSetSize
        return 0
    finally:
        kernel32.CloseHandle(handle)


def tree_memory(root):
    """Mo privés par nom d'exécutable, et le total."""
    by_name = {}
    for pid, name in process_tree(root).items():
        by_name[name] = by_name.get(name, 0) + private_working_set(pid)
    by_name = {name: round(size / 1048576, 1) for name, size in by_name.items()}
    return round(sum(by_name.values()), 1), by_name


def kill_tree(root):
    pids = list(process_tree(root))
    subprocess.run(
        ["taskkill", "/PID", str(root), "/T", "/F"],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    for pid in pids:
        subprocess.run(
            ["taskkill", "/PID", str(pid), "/F"],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )


def vela(name):
    exe = ROOT / "target" / "release" / f"{name}.exe"

    def command(profile, urls, trace):
        env = dict(os.environ, VELA_PROFILE_DIR=profile, VELA_MUTE="1", VELA_EAGER="1")
        if trace:
            env["VELA_TRACE"] = trace
        return [str(exe), *urls], env

    return exe, command


def chromium(path):
    exe = Path(path)

    def command(profile, urls, _trace):
        return [
            str(exe),
            f"--user-data-dir={profile}",
            "--no-first-run",
            "--no-default-browser-check",
            "--mute-audio",
            *urls,
        ], dict(os.environ)

    return exe, command


def firefox_like(path):
    exe = Path(path)

    def command(profile, urls, _trace):
        return [str(exe), "-profile", profile, "-no-remote", "-new-instance", *urls], dict(
            os.environ
        )

    return exe, command


BROWSERS = {
    "vela-wv2": vela("vela-wv2"),
    "vela-cef": vela("vela-cef"),
    "chrome": chromium(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
    "edge": chromium(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"),
    "zen": firefox_like(r"C:\Program Files\Zen Browser\zen.exe"),
}


class Run:
    """Un départ sur un profil neuf, tué et nettoyé à la sortie."""

    def __init__(self, name, urls, trace=False):
        self.exe, self.command = BROWSERS[name]
        self.urls = urls
        self.profile = tempfile.mkdtemp(prefix=f"vela-bench-{name}-")
        self.trace = os.path.join(self.profile, "trace.log") if trace else None

    def __enter__(self):
        command, env = self.command(self.profile, self.urls, self.trace)
        self.process = subprocess.Popen(
            command, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL
        )
        self.pid = self.process.pid
        return self

    def wait_for_window(self, timeout=40):
        created = creation_100ns(self.pid)
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if visible_window(set(process_tree(self.pid))):
                return (now_100ns() - created) / 10000 if created else None
            time.sleep(0.001)
        return None

    def trace_lines(self):
        if not self.trace or not os.path.exists(self.trace):
            return []
        with open(self.trace, encoding="utf-8", errors="replace") as file:
            return [line.rstrip() for line in file]

    def __exit__(self, *_exc):
        kill_tree(self.pid)
        time.sleep(0.8)
        shutil.rmtree(self.profile, ignore_errors=True)


def trace_ms(lines, needle):
    for line in lines:
        if needle in line:
            try:
                return float(line.split("ms]")[0].strip("[+ "))
            except ValueError:
                return None
    return None


def bench_launch(name):
    readings, loaded = [], []
    for index in range(LAUNCH_RUNS + 1):
        with Run(name, [REST], trace=name.startswith("vela")) as run:
            window = run.wait_for_window()
            # Laisser la page arriver, pour le repère « page chargée ».
            time.sleep(2.5)
            page = trace_ms(run.trace_lines(), "page chargée")
        if index == 0:
            continue  # le premier départ n'est pas compté
        readings.append(window)
        if page is not None:
            loaded.append(page)
        print(f"  {name} départ {index}: fenêtre {window and round(window)} ms"
              + (f", page {round(page)} ms" if page else ""), flush=True)
        time.sleep(BETWEEN_STARTS)
    valid = [value for value in readings if value is not None]
    return {
        "window_ms": readings,
        "window_median_ms": round(statistics.median(valid), 1) if valid else None,
        "page_loaded_ms": loaded,
        "page_loaded_median_ms": round(statistics.median(loaded), 1) if loaded else None,
    }


def bench_memory(name):
    with Run(name, [REST]) as run:
        run.wait_for_window()
        time.sleep(SETTLE_ONE)
        rest_total, rest_detail = tree_memory(run.pid)
    print(f"  {name} au repos: {rest_total} Mo", flush=True)
    time.sleep(BETWEEN_STARTS)
    with Run(name, [REST, *SITES]) as run:
        run.wait_for_window()
        time.sleep(SETTLE_TEN)
        ten_total, ten_detail = tree_memory(run.pid)
    print(f"  {name} avec dix sites: {ten_total} Mo", flush=True)
    return {
        "rest_mb": rest_total,
        "rest_detail": rest_detail,
        "with_ten_sites_mb": ten_total,
        "ten_sites_add_mb": round(ten_total - rest_total, 1),
        "ten_detail": ten_detail,
    }


def main():
    if len(sys.argv) < 3 or sys.argv[1] not in ("launch", "memory"):
        sys.exit(__doc__)
    mode, names = sys.argv[1], sys.argv[2:]
    OUT.mkdir(parents=True, exist_ok=True)
    results = {}
    for name in names:
        exe, _ = BROWSERS[name]
        if not exe.exists():
            print(f"{name}: introuvable ({exe})", flush=True)
            continue
        print(f"{name} ({mode})", flush=True)
        results[name] = bench_launch(name) if mode == "launch" else bench_memory(name)
        path = OUT / f"{date.today().isoformat()}-{mode}-{name}.json"
        path.write_text(json.dumps(results[name], indent=2, ensure_ascii=False), encoding="utf-8")
    print(json.dumps(
        {name: {key: value for key, value in result.items() if not key.endswith("detail")}
         for name, result in results.items()},
        indent=2, ensure_ascii=False))


if __name__ == "__main__":
    main()
