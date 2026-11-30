"""Le clavier atteint-il encore la page quand elle passe en plein écran ?

Vela est lancé sur un bureau Windows à part (invisible, sans rien prendre à
l'écran de qui travaille) : là, sa fenêtre est vraiment active, on peut donc
suivre où va le clavier. La page d'essai note chaque touche reçue ; « F » y
bascule le plein écran, comme sur un lecteur vidéo.

    python fullscreen_keys.py [chemin de vela.exe]
"""
import ctypes
import ctypes.wintypes as wt
import http.server
import os
import sys
import threading
import time
import urllib.parse
from pathlib import Path

PORT = 8377
HERE = Path(__file__).resolve().parent
EXE = Path(sys.argv[1]) if len(sys.argv) > 1 else HERE.parent / "target" / "release" / "vela.exe"
DATA = HERE / "out" / "data-fullscreen"

PAGE = b"""<!doctype html><meta charset=utf-8><title>Touches</title>
<body style="background:#fff"><button id=b>bouton</button><input id=i><script>
const say = (m) => fetch('/log?' + encodeURIComponent(m)).catch(() => {});
addEventListener('keydown', (e) => {
  say('touche ' + e.code + ' plein=' + !!document.fullscreenElement + ' focus=' + document.hasFocus());
  if (e.code === 'KeyF') {
    if (document.fullscreenElement) document.exitFullscreen();
    else document.documentElement.requestFullscreen().catch((err) => say('refus ' + err));
  }
});
addEventListener('click', (e) => {
  say('clic plein=' + !!document.fullscreenElement);
  if (document.fullscreenElement) document.exitFullscreen();
  else document.documentElement.requestFullscreen().catch((err) => say('refus ' + err));
});
document.addEventListener('fullscreenchange', () => say('bascule plein=' + !!document.fullscreenElement));
setInterval(() => say('etat focus=' + document.hasFocus() + ' plein=' + !!document.fullscreenElement), 1500);
say('page prete');
</script>"""

START = time.time()
LOG = []


def note(text):
    line = f"{time.time() - START:6.2f}  {text}"
    LOG.append(line)
    print(line, flush=True)


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path.startswith("/log?"):
            text = urllib.parse.unquote(self.path[5:])
            if not text.startswith("etat") or os.environ.get("VERBOSE"):
                note("page : " + text)
            self.send_response(204)
            self.end_headers()
        else:
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            self.wfile.write(PAGE)

    def log_message(self, *_):
        pass


user32 = ctypes.WinDLL("user32", use_last_error=True)
kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
user32.CreateDesktopW.restype = wt.HANDLE
user32.CreateDesktopW.argtypes = [wt.LPCWSTR, wt.LPCWSTR, ctypes.c_void_p, wt.DWORD, wt.DWORD, ctypes.c_void_p]
user32.SetThreadDesktop.argtypes = [wt.HANDLE]
user32.CloseDesktop.argtypes = [wt.HANDLE]
user32.PostMessageW.argtypes = [wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM]
user32.IsChild.argtypes = [wt.HWND, wt.HWND]
user32.GetParent.restype = wt.HWND
user32.GetParent.argtypes = [wt.HWND]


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


class GUITHREADINFO(ctypes.Structure):
    _fields_ = [
        ("cbSize", wt.DWORD), ("flags", wt.DWORD), ("hwndActive", wt.HWND), ("hwndFocus", wt.HWND),
        ("hwndCapture", wt.HWND), ("hwndMenuOwner", wt.HWND), ("hwndMoveSize", wt.HWND),
        ("hwndCaret", wt.HWND), ("rcCaret", wt.RECT),
    ]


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
        if owner.value == pid and user32.IsWindowVisible(hwnd):
            rect = wt.RECT()
            user32.GetWindowRect(hwnd, ctypes.byref(rect))
            if rect.right - rect.left > 300:
                found.append(hwnd)
        return True

    user32.EnumWindows(visit, 0)
    return found[0] if found else None


def focus_of(window):
    thread = user32.GetWindowThreadProcessId(window, None)
    info = GUITHREADINFO(cbSize=ctypes.sizeof(GUITHREADINFO))
    user32.GetGUIThreadInfo(thread, ctypes.byref(info))
    return info.hwndFocus


def describe(window):
    focus = focus_of(window)
    rect = wt.RECT()
    user32.GetWindowRect(window, ctypes.byref(rect))
    chain = []
    hwnd = focus
    while hwnd and len(chain) < 8:
        chain.append(class_of(hwnd))
        if hwnd == window:
            break
        hwnd = user32.GetParent(hwnd)
    where = "la fenêtre de Vela elle-même" if focus == window else " < ".join(chain) or "aucune"
    front = user32.GetForegroundWindow()
    note(f"clavier sur : {where} | fenêtre {rect.right - rect.left}x{rect.bottom - rect.top} | "
         f"premier plan : {'Vela' if front == window else class_of(front) if front else 'aucune'}")
    return focus


def page_window(window):
    found = []

    @ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
    def visit(hwnd, _):
        if class_of(hwnd) == "Chrome_WidgetWin_1" and user32.IsWindowVisible(hwnd):
            found.append(hwnd)
        return True

    user32.EnumChildWindows(window, visit, 0)
    return found[0] if found else None


def click(window, x, y):
    page = page_window(window)
    note(f"-> clic dans la page ({x}, {y})")
    if not page:
        note("   (page introuvable)")
        return
    where = (y << 16) | x
    user32.PostMessageW(page, 0x0200, 0, where)
    time.sleep(0.05)
    user32.PostMessageW(page, 0x0201, 1, where)
    time.sleep(0.06)
    user32.PostMessageW(page, 0x0202, 0, where)


def press(window, vk, scan, name):
    focus = focus_of(window)
    note(f"-> touche {name}")
    if not focus:
        note("   (aucune fenêtre n'a le clavier)")
        return
    user32.PostMessageW(focus, 0x0100, vk, 1 | (scan << 16))
    time.sleep(0.05)
    user32.PostMessageW(focus, 0x0101, vk, 1 | (scan << 16) | (0xC0 << 24))


def main():
    server = http.server.ThreadingHTTPServer(("127.0.0.1", PORT), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()

    desktop = user32.CreateDesktopW("VelaEssai", None, None, 0, 0x10000000, None)
    if not desktop:
        raise ctypes.WinError(ctypes.get_last_error())
    if not user32.SetThreadDesktop(desktop):
        raise ctypes.WinError(ctypes.get_last_error())

    env = dict(os.environ)
    env.pop("VELA_DEV_BACKGROUND", None)
    env.update({"VELA_DATA_DIR": str(DATA), "VELA_MUTE": "1", "VELA_REGISTRY_TEST": "1"})
    for extra in os.environ.get("VELA_EXTRA", "").split(";"):
        if "=" in extra:
            key, value = extra.split("=", 1)
            env[key] = value
    block = ctypes.create_unicode_buffer("".join(f"{key}={value}\0" for key, value in env.items()) + "\0")
    startup = STARTUPINFO(cb=ctypes.sizeof(STARTUPINFO), lpDesktop="VelaEssai")
    process = PROCESS_INFORMATION()
    url = os.environ.get("TEST_URL", f"http://127.0.0.1:{PORT}/")
    command = ctypes.create_unicode_buffer(f'"{EXE}" {url}')
    if not kernel32.CreateProcessW(None, command, None, None, False, 0x00000400, block, str(EXE.parent),
                                   ctypes.byref(startup), ctypes.byref(process)):
        raise ctypes.WinError(ctypes.get_last_error())
    note(f"Vela lancé (pid {process.dwProcessId})")

    try:
        window = None
        for _ in range(60):
            time.sleep(0.5)
            window = main_window(process.dwProcessId)
            if window and ("TEST_URL" in os.environ or any("page prete" in line for line in LOG)):
                break
        if not window:
            note("ECHEC : pas de fenêtre")
            return
        time.sleep(float(os.environ.get("TEST_WAIT", "2.5")))
        describe(window)
        press(window, 0x4B, 0x25, "K (avant le plein écran)")
        time.sleep(1.0)
        if os.environ.get("TEST_MODE") == "clic":
            click(window, 600, 500)
        else:
            press(window, 0x46, 0x21, "F (entrer en plein écran)")
        time.sleep(3.0)
        describe(window)
        if os.environ.get("TEST_HOLD"):
            # Laisser jouer les actions de VELA_DEV_ACTIONS (fermer l'onglet,
            # en ouvrir un autre), puis voir si l'interface est revenue.
            time.sleep(float(os.environ["TEST_HOLD"]))
            describe(window)
            style = user32.GetWindowLongW(window, -16) & 0xFFFFFFFF
            note("fenêtre " + ("avec son cadre" if style & 0x00C00000 else "sans cadre (plein écran)"))
            return
        if os.environ.get("TEST_AWAY"):
            # Comme un Alt+Tab aller-retour : la fenêtre perd puis reprend la main.
            note("-> la fenêtre est désactivée puis réactivée")
            user32.PostMessageW(window, 0x0006, 0, 0)
            time.sleep(0.5)
            user32.PostMessageW(window, 0x0006, 1, 0)
            time.sleep(1.0)
            describe(window)
        press(window, 0x4B, 0x25, "K (en plein écran)")
        time.sleep(1.0)
        press(window, 0x20, 0x39, "Espace (en plein écran)")
        time.sleep(1.0)
        press(window, 0x1B, 0x01, "Échap (sortir)")
        time.sleep(3.0)
        describe(window)
        press(window, 0x4B, 0x25, "K (après)")
        time.sleep(1.0)
    finally:
        log = DATA / "vela.log"
        if log.exists():
            for line in log.read_text(encoding="utf-8", errors="replace").splitlines():
                if "média" in line or "plein écran" in line or "page" in line:
                    print("   journal :", line)
        kernel32.TerminateProcess(process.hProcess, 0)
        time.sleep(0.5)
        user32.CloseDesktop(desktop)


if __name__ == "__main__":
    main()
