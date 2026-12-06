"""Fond pendant le chargement, et onglets ouverts en arrière-plan.

Vela est lancé sur un bureau Windows à part (rien à l'écran de qui travaille).
Un petit serveur local répond lentement (3 s) à /slow ; une capture de la
fenêtre est prise à intervalles réguliers et le pixel du centre de la page est
noté. Le mode « blank » sert une page sans fond (doit rester blanche après), le
mode « tabs » clique un lien target=_blank et lit session.json.

    python -I loading_check.py <vela.exe> <dossier de sortie> [slow|blank|tabs]
"""
import ctypes
import ctypes.wintypes as wt
import http.server
import json
import os
import struct
import subprocess
import sys
import threading
import time
import zlib
from pathlib import Path

PORT = 8378
EXE = Path(sys.argv[1])
OUT = Path(sys.argv[2])
MODE = sys.argv[3] if len(sys.argv) > 3 else "slow"
DATA = OUT / "data"
OUT.mkdir(parents=True, exist_ok=True)

PAGES = {
    "/slow": b"<!doctype html><meta charset=utf-8><title>Lente</title><body style='background:#fff'><h1>Page lente</h1>",
    "/blank": b"<!doctype html><meta charset=utf-8><title>Sans fond</title><h1>Sans fond</h1>",
    "/tabs": b"<!doctype html><meta charset=utf-8><title>Origine</title><body style='background:#fff;margin:0'>"
             b"<a id=l href='/slow' target=_blank style='display:block;width:700px;height:500px;background:#9cf'>ouvrir</a>",
}


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        body = PAGES.get(self.path.split("?")[0])
        if body is None:
            self.send_response(404)
            self.end_headers()
            return
        if self.path.startswith(("/slow", "/blank")):
            time.sleep(3)
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


user32 = ctypes.WinDLL("user32", use_last_error=True)
gdi32 = ctypes.WinDLL("gdi32", use_last_error=True)
kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
user32.CreateDesktopW.restype = wt.HANDLE
user32.CreateDesktopW.argtypes = [wt.LPCWSTR, wt.LPCWSTR, ctypes.c_void_p, wt.DWORD, wt.DWORD, ctypes.c_void_p]
user32.SetThreadDesktop.argtypes = [wt.HANDLE]
user32.PostMessageW.argtypes = [wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM]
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
gdi32.BitBlt.argtypes = [wt.HDC, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int, wt.HDC, ctypes.c_int, ctypes.c_int, wt.DWORD]
gdi32.GetDIBits.argtypes = [wt.HDC, wt.HBITMAP, wt.UINT, wt.UINT, ctypes.c_void_p, ctypes.c_void_p, wt.UINT]


class STARTUPINFO(ctypes.Structure):
    _fields_ = [
        ("cb", wt.DWORD), ("lpReserved", wt.LPWSTR), ("lpDesktop", wt.LPWSTR), ("lpTitle", wt.LPWSTR),
        ("dwX", wt.DWORD), ("dwY", wt.DWORD), ("dwXSize", wt.DWORD), ("dwYSize", wt.DWORD),
        ("dwXCountChars", wt.DWORD), ("dwYCountChars", wt.DWORD), ("dwFillAttribute", wt.DWORD),
        ("dwFlags", wt.DWORD), ("wShowWindow", wt.WORD), ("cbReserved2", wt.WORD),
        ("lpReserved2", ctypes.c_void_p), ("hStdInput", wt.HANDLE), ("hStdOutput", wt.HANDLE),
        ("hStdError", wt.HANDLE),
    ]


class PROCESS_INFORMATION(ctypes.Structure):
    _fields_ = [("hProcess", wt.HANDLE), ("hThread", wt.HANDLE), ("dwProcessId", wt.DWORD), ("dwThreadId", wt.DWORD)]


class BITMAPINFOHEADER(ctypes.Structure):
    _fields_ = [("biSize", wt.DWORD), ("biWidth", wt.LONG), ("biHeight", wt.LONG), ("biPlanes", wt.WORD),
                ("biBitCount", wt.WORD), ("biCompression", wt.DWORD), ("biSizeImage", wt.DWORD),
                ("biXPelsPerMeter", wt.LONG), ("biYPelsPerMeter", wt.LONG), ("biClrUsed", wt.DWORD),
                ("biClrImportant", wt.DWORD)]


def class_of(hwnd):
    buffer = ctypes.create_unicode_buffer(128)
    user32.GetClassNameW(hwnd, buffer, 128)
    return buffer.value


def main_window(pid):
    found = []

    @ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
    def visit(hwnd, _):
        owner = wt.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        if owner.value == pid and class_of(hwnd) == "Zed::Window":
            found.append(hwnd)
        return True

    user32.EnumWindows(visit, 0)
    return found[0] if found else None


def page_window(window):
    found = []

    @ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
    def visit(hwnd, _):
        if class_of(hwnd) == "Chrome_WidgetWin_1" and user32.IsWindowVisible(hwnd):
            found.append(hwnd)
        return True

    user32.EnumChildWindows(window, visit, 0)
    return found[0] if found else None


def capture(hwnd, screen_copy=False):
    rect = wt.RECT()
    user32.GetWindowRect(hwnd, ctypes.byref(rect))
    width, height = rect.right - rect.left, rect.bottom - rect.top
    screen = user32.GetDC(None)
    memory = gdi32.CreateCompatibleDC(screen)
    bitmap = gdi32.CreateCompatibleBitmap(screen, width, height)
    old = gdi32.SelectObject(memory, bitmap)
    if screen_copy:
        # Copie de l'écran du bureau d'essai : ce que verrait vraiment l'utilisateur.
        gdi32.BitBlt(memory, 0, 0, width, height, screen, rect.left, rect.top, 0x00CC0020)
    else:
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
        row[0::4], row[2::4] = row[2::4], row[0::4]
        rows.append(0)
        rows.extend(row)

    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(bytes(rows), 6)) + chunk(b"IEND", b"")
    Path(path).write_bytes(png)


def pixel(shot, x, y):
    width, _, data = shot
    i = (y * width + x) * 4
    return f"({data[i + 2]},{data[i + 1]},{data[i]},a{data[i + 3]})"


def main():
    server = http.server.ThreadingHTTPServer(("127.0.0.1", PORT), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    desktop = user32.CreateDesktopW("VelaEssaiFond", None, None, 0, 0x10000000, None)
    if not desktop or not user32.SetThreadDesktop(desktop):
        raise ctypes.WinError(ctypes.get_last_error())
    env = dict(os.environ)
    env.pop("VELA_DEV_BACKGROUND", None)
    env.update({"VELA_DATA_DIR": str(DATA), "VELA_MUTE": "1", "VELA_REGISTRY_TEST": "1"})
    for extra in os.environ.get("VELA_EXTRA", "").split(";"):
        if "=" in extra:
            key, value = extra.split("=", 1)
            env[key] = value
    block = ctypes.create_unicode_buffer("".join(f"{k}={v}\0" for k, v in env.items()) + "\0")
    startup = STARTUPINFO(cb=ctypes.sizeof(STARTUPINFO), lpDesktop="VelaEssaiFond")
    process = PROCESS_INFORMATION()
    url = f"http://127.0.0.1:{PORT}/{MODE if MODE != 'tabs' else 'tabs'}"
    command = ctypes.create_unicode_buffer(f'"{EXE}" {url}')
    if not kernel32.CreateProcessW(None, command, None, None, False, 0x00000400, block, str(EXE.parent),
                                   ctypes.byref(startup), ctypes.byref(process)):
        raise ctypes.WinError(ctypes.get_last_error())
    start = time.time()
    try:
        window = None
        while not window and time.time() - start < 30:
            time.sleep(0.1)
            window = main_window(process.dwProcessId)
        print(f"fenêtre après {time.time() - start:.1f}s", flush=True)
        time.sleep(3); r = wt.RECT(); user32.GetWindowRect(window, ctypes.byref(r)); print("visible", user32.IsWindowVisible(window), r.left, r.top, r.right, r.bottom, flush=True)
        if MODE == "tabs":
            time.sleep(4)
            page = page_window(window)
            where = (300 << 16) | 400
            for message, wparam in ((0x0200, 0), (0x0201, 1), (0x0202, 0)):
                user32.PostMessageW(page, message, wparam, where)
                time.sleep(0.06)
            time.sleep(6)
            session = json.loads((DATA / "session.json").read_text(encoding="utf-8"))
            print("actif :", session.get("active"))
            for tab in session["tabs"]:
                print("  onglet", tab["id"], tab["kind"], tab["url"])
            save_png(OUT / "tabs.png", *capture(window)[:2], capture(window)[2])
            return
        last = None
        saved = 0
        while time.time() - start < 12:
            window = main_window(process.dwProcessId) or window
            shot = capture(window)
            width, height, _ = shot
            state = (pixel(shot, width // 2, height // 2), pixel(shot, width // 2, 3 * height // 4))
            if state != last:
                last = state
                save_png(OUT / f"{MODE}-{saved:02d}.png", width, height, shot[2])
                print(f"t={time.time() - start:5.2f}s image {saved:02d} centre={state[0]} bas={state[1]}", flush=True)
                saved += 1
            time.sleep(0.05)
    finally:
        kernel32.TerminateProcess(process.hProcess, 0)
        time.sleep(0.5)
        user32.CloseDesktop(desktop)


if __name__ == "__main__":
    main()
