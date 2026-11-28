"""Lance un prototype EN ARRIÈRE-PLAN (hors écran, sans focus), attend, et
enregistre l'image de sa fenêtre sans jamais l'afficher (PrintWindow).

  python shot.py vela-wv2 sortie.png [--wait 6] [--keep] [--env NOM=VALEUR]... [adresses...]

Avec --keep le processus reste ouvert et son pid est affiché ; `python shot.py
--pid 1234 sortie.png` rephotographie une fenêtre déjà ouverte.
"""

import argparse
import ctypes
import ctypes.wintypes as wt
import os
import struct
import subprocess
import sys
import time
import zlib
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
OUT = HERE / "out"

user32 = ctypes.WinDLL("user32", use_last_error=True)
gdi32 = ctypes.WinDLL("gdi32", use_last_error=True)
user32.SetProcessDPIAware()
user32.GetDC.restype = wt.HDC
user32.GetDC.argtypes = [wt.HWND]
user32.ReleaseDC.argtypes = [wt.HWND, wt.HDC]
user32.PrintWindow.argtypes = [wt.HWND, wt.HDC, wt.UINT]
gdi32.CreateCompatibleDC.restype = wt.HDC
gdi32.CreateCompatibleDC.argtypes = [wt.HDC]
gdi32.CreateCompatibleBitmap.restype = wt.HBITMAP
gdi32.CreateCompatibleBitmap.argtypes = [wt.HDC, ctypes.c_int, ctypes.c_int]
gdi32.SelectObject.restype = wt.HGDIOBJ
gdi32.SelectObject.argtypes = [wt.HDC, wt.HGDIOBJ]
gdi32.DeleteObject.argtypes = [wt.HGDIOBJ]
gdi32.DeleteDC.argtypes = [wt.HDC]
gdi32.GetDIBits.argtypes = [wt.HDC, wt.HBITMAP, wt.UINT, wt.UINT, ctypes.c_void_p,
                            ctypes.c_void_p, wt.UINT]

WNDENUMPROC = ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)


class BITMAPINFOHEADER(ctypes.Structure):
    _fields_ = [("biSize", wt.DWORD), ("biWidth", wt.LONG), ("biHeight", wt.LONG),
                ("biPlanes", wt.WORD), ("biBitCount", wt.WORD), ("biCompression", wt.DWORD),
                ("biSizeImage", wt.DWORD), ("biXPelsPerMeter", wt.LONG),
                ("biYPelsPerMeter", wt.LONG), ("biClrUsed", wt.DWORD),
                ("biClrImportant", wt.DWORD)]


def main_window(pid):
    """La fenêtre gpui (classe Zed::Window) de ce processus."""
    found = []

    def visit(hwnd, _lparam):
        owner = wt.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        if owner.value == pid:
            name = ctypes.create_unicode_buffer(64)
            user32.GetClassNameW(hwnd, name, 64)
            if name.value == "Zed::Window":
                found.append(hwnd)
                return False
        return True

    user32.EnumWindows(WNDENUMPROC(visit), 0)
    return found[0] if found else None


def on_screen_windows(root_pid):
    """Les fenêtres visibles du processus (et de ses enfants) qui touchent le bureau."""
    import bench
    pids = set(bench.process_tree(root_pid))
    found = []

    def visit(hwnd, _lparam):
        owner = wt.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        if owner.value in pids and user32.IsWindowVisible(hwnd):
            rect = wt.RECT()
            user32.GetWindowRect(hwnd, ctypes.byref(rect))
            if rect.right > 0 and rect.bottom > 0 and rect.right - rect.left > 8 and rect.bottom - rect.top > 8:
                name = ctypes.create_unicode_buffer(64)
                user32.GetClassNameW(hwnd, name, 64)
                found.append((name.value, rect.left, rect.top, rect.right - rect.left, rect.bottom - rect.top))
        return True

    user32.EnumWindows(WNDENUMPROC(visit), 0)
    return found


def capture(hwnd):
    rect = wt.RECT()
    user32.GetWindowRect(hwnd, ctypes.byref(rect))
    width, height = rect.right - rect.left, rect.bottom - rect.top
    screen = user32.GetDC(None)
    memory = gdi32.CreateCompatibleDC(screen)
    bitmap = gdi32.CreateCompatibleBitmap(screen, width, height)
    old = gdi32.SelectObject(memory, bitmap)
    # 2 = PW_RENDERFULLCONTENT : l'image composée par Windows, page comprise.
    user32.PrintWindow(hwnd, memory, 2)
    header = BITMAPINFOHEADER()
    header.biSize = ctypes.sizeof(header)
    header.biWidth, header.biHeight = width, -height
    header.biPlanes, header.biBitCount = 1, 32
    pixels = ctypes.create_string_buffer(width * height * 4)
    gdi32.GetDIBits(memory, bitmap, 0, height, pixels, ctypes.byref(header), 0)
    gdi32.SelectObject(memory, old)
    gdi32.DeleteObject(bitmap)
    gdi32.DeleteDC(memory)
    user32.ReleaseDC(None, screen)
    return width, height, pixels.raw


def save_png(path, width, height, bgra):
    rows = bytearray()
    stride = width * 4
    for y in range(height):
        row = bytearray(bgra[y * stride:(y + 1) * stride])
        row[0::4], row[2::4] = row[2::4], row[0::4]  # BGRA -> RGBA
        row[3::4] = b"\xff" * width
        rows.append(0)
        rows.extend(row)

    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(bytes(rows), 6)) + chunk(b"IEND", b"")
    Path(path).write_bytes(png)


def kill(pid, image=None):
    """Arrête ce processus et ceux qu'il a lancés, et eux seuls : jamais par
    nom de programme, l'utilisateur peut avoir son propre Vela ouvert."""
    import bench
    pids = list(bench.process_tree(pid))
    subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"],
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    for other in pids:
        subprocess.run(["taskkill", "/PID", str(other), "/F"],
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("exe", nargs="?")
    parser.add_argument("out")
    parser.add_argument("urls", nargs="*")
    parser.add_argument("--wait", type=float, default=6)
    parser.add_argument("--keep", action="store_true")
    parser.add_argument("--pid", type=int)
    parser.add_argument("--env", action="append", default=[])
    args = parser.parse_args()
    OUT.mkdir(parents=True, exist_ok=True)
    out = OUT / args.out

    if args.pid:
        pid, image = args.pid, None
    else:
        trace = OUT / f"trace-{out.stem}.log"
        trace.unlink(missing_ok=True)
        env = dict(os.environ, VELA_DEV_BACKGROUND="1", VELA_MUTE="1", VELA_TRACE=str(trace))
        for pair in args.env:
            name, _, value = pair.partition("=")
            env[name] = value
        image = f"{args.exe}.exe"
        errors = open(OUT / f"{args.exe}-stderr.log", "w", encoding="utf-8")
        process = subprocess.Popen(
            [str(ROOT / "target" / "release" / image), *args.urls],
            env=env, stdout=subprocess.DEVNULL, stderr=errors)
        pid = process.pid
        # Garde-fou : en mode arrière-plan, rien ne doit apparaître à l'écran.
        # Au premier signe d'une fenêtre visible sur le bureau, tout est arrêté.
        deadline = time.monotonic() + args.wait
        while time.monotonic() < deadline:
            stray = on_screen_windows(pid)
            if stray:
                kill(pid, image)
                print("ARRÊT : fenêtre apparue à l'écran :", stray)
                sys.exit(3)
            time.sleep(0.05)
        if process.poll() is not None:
            print(f"PROCESSUS TERMINÉ, code {process.returncode}")
            sys.exit(1)
        if trace.exists():
            print(trace.read_text(encoding="utf-8", errors="replace").rstrip())

    hwnd = main_window(pid)
    if not hwnd:
        print("PAS DE FENÊTRE")
        if not args.keep and not args.pid:
            kill(pid, image)
        sys.exit(1)
    width, height, pixels = capture(hwnd)
    save_png(out, width, height, pixels)
    print(f"capture: {out} ({width}x{height}) pid={pid}")
    if not args.keep and not args.pid:
        kill(pid, image)


if __name__ == "__main__":
    main()
