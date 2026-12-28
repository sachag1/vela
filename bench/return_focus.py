"""Le clavier revient-il où il était quand on revient sur Vela ?

Vela est lancé sur un bureau Windows à part (voir `fullscreen_keys.py`) : rien
n'apparaît à l'écran et le clavier de qui travaille n'est pas pris. Une seconde
fenêtre, à nous, y joue le rôle de l'autre programme : on passe de l'une à
l'autre, puis on envoie une touche là où Windows l'enverrait, et la page dit si
elle l'a reçue.

Un bureau caché n'a pas de fenêtre de premier plan : SetForegroundWindow y
échoue. On relie donc la file d'entrée de notre fenêtre à celle de Vela, et
SetActiveWindow fait passer l'activation et le clavier de l'une à l'autre. Vela
reçoit les mêmes messages qu'avec Alt+Tab ; seul le premier plan manque.

    python return_focus.py <vela.exe compilé avec --features dev-tools> [cas...]
"""
import ctypes
import ctypes.wintypes as wt
import http.server
import os
import shutil
import sys
import threading
import time
import urllib.parse
from pathlib import Path

EXE = Path(sys.argv[1]).resolve()
sys.argv = sys.argv[:1] + sys.argv[2:]
import fullscreen_keys as fk  # noqa: E402  (lit sys.argv à l'import)

CASES = sys.argv[1:] or ["page", "champ", "vite", "reduite", "plein", "barre", "deux", "cadre", "cadre-plein",
                         "recherche", "retouches", "menu", "champ-recherche",
                         "accueil", "accueil-reglages", "reglages", "historique"]
# (un autre port par essai lancé en même temps : le dossier de données suit)
PORT = int(os.environ.get("PORT", "8378"))
DATA = fk.HERE / "out" / f"data-return-{PORT}"
DESKTOP = f"VelaRetour{os.getpid()}"
TRIES = int(os.environ.get("TRIES", "4"))
user32, kernel32, note = fk.user32, fk.kernel32, fk.note

user32.CreateWindowExW.restype = wt.HWND
user32.CreateWindowExW.argtypes = [wt.DWORD, wt.LPCWSTR, wt.LPCWSTR, wt.DWORD, ctypes.c_int, ctypes.c_int,
                                   ctypes.c_int, ctypes.c_int, wt.HWND, wt.HMENU, wt.HINSTANCE, ctypes.c_void_p]
user32.SetActiveWindow.argtypes = [wt.HWND]
user32.GetActiveWindow.restype = wt.HWND
user32.ShowWindowAsync.argtypes = [wt.HWND, ctypes.c_int]

PAGE = """<!doctype html><meta charset=utf-8><title>Page %(name)s</title>
<body style="background:#fff"><input id=i><script>
const say = (m) => fetch('/log?' + encodeURIComponent('%(name)s ' + m)).catch(() => {});
addEventListener('keydown', (e) => {
  say('touche ' + e.code + ' dans=' + document.activeElement.tagName + ' focus=' + document.hasFocus());
  if (e.code === 'KeyF') document.documentElement.requestFullscreen().catch((err) => say('refus ' + err));
  if (e.code === 'KeyI') { e.preventDefault(); document.getElementById('i').focus(); }
});
say('prete');
</script>"""
# (un lecteur vidéo intégré : la page d'un autre site dans un cadre)
FRAME = """<!doctype html><meta charset=utf-8><title>Cadre</title><body style="margin:0;background:#ddd">
<iframe src="http://localhost:%d/a" allow="fullscreen" style="width:900px;height:600px;border:0"></iframe>
<script>addEventListener('keydown', (e) => fetch('/log?' + encodeURIComponent('cadre touche ' + e.code)))</script>""" % PORT
LOG = []


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        body = b""
        if self.path.startswith("/log?"):
            LOG.append(urllib.parse.unquote(self.path[5:]))
        elif self.path in ("/a", "/b"):
            body = (PAGE % {"name": self.path[1:]}).encode()
        elif self.path == "/cadre":
            body = FRAME.encode()
        self.send_response(200 if body else 204)
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


def nap(seconds):
    """Attend en répondant à Windows : notre fenêtre partage la file de Vela,
    qui se figerait si nous ne lisions pas nos messages."""
    message, end = wt.MSG(), time.time() + seconds
    while time.time() < end:
        while user32.PeekMessageW(ctypes.byref(message), None, 0, 0, 1):
            user32.DispatchMessageW(ctypes.byref(message))
        time.sleep(0.005)


def until(test, seconds):
    end = time.time() + seconds
    while time.time() < end:
        if test():
            return True
        nap(0.02)
    return False


class Vela:
    def __init__(self, urls):
        # (le moteur met un instant à lâcher les fichiers de l'essai d'avant)
        until(lambda: shutil.rmtree(DATA, ignore_errors=True) or not DATA.exists(), 15)
        DATA.mkdir(parents=True)
        self.feed, self.trace = DATA / "feed.txt", DATA / "trace.log"
        self.feed.write_text("", encoding="utf-8")
        # (sur un dossier neuf, le tour de bienvenue s'ouvre et garde le clavier)
        (DATA / "tour.json").write_text('{"state":"skipped","step":"welcome"}', encoding="utf-8")
        env = dict(os.environ)
        env.pop("VELA_DEV_BACKGROUND", None)
        env.update({"VELA_DATA_DIR": str(DATA), "VELA_MUTE": "1", "VELA_REGISTRY_TEST": "1",
                    "VELA_TRACE": str(self.trace), "VELA_DEV_FEED": str(self.feed)})
        block = ctypes.create_unicode_buffer("".join(f"{k}={v}\0" for k, v in env.items()) + "\0")
        startup = fk.STARTUPINFO(cb=ctypes.sizeof(fk.STARTUPINFO), lpDesktop=DESKTOP)
        self.process = fk.PROCESS_INFORMATION()
        command = ctypes.create_unicode_buffer(f'"{EXE}" {urls}')
        if not kernel32.CreateProcessW(None, command, None, None, False, 0x400, block, str(EXE.parent),
                                       ctypes.byref(startup), ctypes.byref(self.process)):
            raise ctypes.WinError(ctypes.get_last_error())
        if not until(lambda: "a prete" in LOG, 30):
            os.system(f"taskkill /T /F /PID {self.process.dwProcessId} >nul 2>&1")
            raise SystemExit("ECHEC : la page n'est jamais prête")
        nap(3)
        self.window = fk.main_window(self.process.dwProcessId)
        self.thread = user32.GetWindowThreadProcessId(self.window, None)
        if not user32.AttachThreadInput(kernel32.GetCurrentThreadId(), self.thread, True):
            raise ctypes.WinError(ctypes.get_last_error())

    def do(self, action, wait=1.5):
        with self.feed.open("a", encoding="utf-8") as feed:
            feed.write(action + "\n")
        nap(wait)

    def holder(self):
        focus = fk.focus_of(self.window)
        return "aucune" if not focus else "interface" if focus == self.window else fk.class_of(focus)

    def key(self, vk, scan, wait=0.5):
        """La touche, envoyée à la fenêtre qui a le clavier. Rend ce que la page a dit."""
        before = len(LOG)
        focus = fk.focus_of(self.window)
        if focus:
            user32.PostMessageW(focus, 0x0100, vk, 1 | (scan << 16))
            nap(0.03)
            user32.PostMessageW(focus, 0x0101, vk, 1 | (scan << 16) | (0xC0 << 24))
        until(lambda: any("touche" in line for line in LOG[before:]), wait)
        return next((line for line in LOG[before:] if "touche" in line), "")

    def shortcut(self, vk, scan):
        """Ctrl + une touche, envoyée là où est le clavier."""
        state = (ctypes.c_ubyte * 256)()
        state[0x11] = state[0xA2] = 0x80
        user32.SetKeyboardState(state)
        user32.PostMessageW(fk.focus_of(self.window), 0x0100, vk, 1 | (scan << 16))
        nap(0.2)
        user32.SetKeyboardState((ctypes.c_ubyte * 256)())
        nap(0.6)

    def write(self, text):
        for letter in text:
            user32.PostMessageW(fk.focus_of(self.window), 0x0102, ord(letter), 1)
            nap(0.01)
        nap(0.4)

    def pages(self):
        """Les pages à l'écran."""
        found = []

        @ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
        def visit(hwnd, _):
            if fk.class_of(hwnd) == "Chrome_WidgetWin_1" and user32.IsWindowVisible(hwnd):
                found.append(hwnd)
            return True

        user32.EnumChildWindows(self.window, visit, 0)
        return found

    def click(self, page):
        for message, held in ((0x0200, 0), (0x0201, 1), (0x0202, 0)):
            user32.PostMessageW(page, message, held, (300 << 16) | 200)
            nap(0.06)
        nap(1)

    def stop(self):
        user32.AttachThreadInput(kernel32.GetCurrentThreadId(), self.thread, False)
        os.system(f"taskkill /T /F /PID {self.process.dwProcessId} >nul 2>&1")
        # (relancé avant que celui-ci soit éteint, le suivant le croirait
        # encore ouvert et s'arrêterait aussitôt)
        kernel32.WaitForSingleObject(wt.HANDLE(self.process.hProcess), 15000)
        nap(0.8)


def away_and_back(vela, other, how, pause):
    if how == "reduite":
        user32.ShowWindowAsync(vela.window, 6)
        nap(0.3)
    user32.SetActiveWindow(other)
    nap(pause)
    left = user32.GetActiveWindow() == other
    if how == "reduite":
        user32.ShowWindowAsync(vela.window, 9)
        nap(0.3)
    user32.SetActiveWindow(vela.window)
    return left


PANELS = {"reglages": "settings:appearance", "historique": "history", "accueil-reglages": "settings:appearance"}


def play_interface(case, vela, other):
    """L'accueil sans page, ou un panneau ouvert : au retour, le clavier est à
    l'interface, et il sert. Sur une page, Échap ferme le panneau et lui rend le
    clavier. Sur l'accueil, Ctrl+T puis une adresse ouvrent une page ; que le
    panneau y soit bien ouvert puis fermé n'est pas vérifié."""
    home, good = case.startswith("accueil"), 0
    for index in range(TRIES):
        if home:
            vela.do("close")
        if case in PANELS:
            vela.do(PANELS[case])
        left = away_and_back(vela, other, "reduite" if index % 2 else case, 1.0)
        nap(0.7)
        holder = vela.holder()
        stray = "" if home else vela.key(0x4B, 0x25)
        if case in PANELS:
            vela.key(0x1B, 0x01)
            nap(0.8)
        if home:
            LOG.clear()
            vela.shortcut(0x54, 0x14)
            vela.write(f"http://127.0.0.1:{PORT}/b")
            vela.key(0x0D, 0x1C)
            answer = "ouverte" if until(lambda: "b prete" in LOG, 6) else ""
            nap(1)
        else:
            answer = vela.key(0x4B, 0x25)
        ok = left and holder == "interface" and not stray and bool(answer)
        good += ok
        note(f"[{case}] retour {index + 1} : partie={left} clavier={holder} échappée={stray or 'non'} "
             f"ensuite={answer or 'RIEN'} -> {'bon' if ok else 'PERDU'}")
    return good == TRIES


def play(case, other):
    LOG.clear()
    vela = Vela(f"http://127.0.0.1:{PORT}/{'cadre' if case.startswith('cadre') else 'a'}")
    expected, good = "BODY", 0
    try:
        user32.SetActiveWindow(vela.window)
        nap(1)
        fk.click(vela.window, 300, 300)
        nap(0.5)
        if case in PANELS or case == "accueil":
            return play_interface(case, vela, other)
        if case == "champ":
            vela.key(0x49, 0x17)
            expected = "INPUT"
        elif case in ("plein", "cadre-plein"):
            vela.key(0x46, 0x21)
            nap(1.5)
        elif case == "barre":
            vela.do("bar")
        elif case == "deux":
            # la page b dans un second onglet, puis les deux côte à côte
            vela.do("bar")
            vela.do(f"type:http://127.0.0.1:{PORT}/b")
            vela.do("enter", 3)
            for index in (0, 1):  # (l'onglet courant, lui, ne fait rien)
                vela.do(f"split-with:{index}", 2)
            pages = vela.pages()
            note(f"[{case}] pages affichées : {len(pages)}")
            if len(pages) != 2:
                return False
        elif case == "champ-recherche":
            vela.do("find")
        elif case in ("recherche", "retouches", "menu"):
            # ouvert, puis un clic dans la page : c'est elle qui a le clavier
            vela.do({"recherche": "find", "retouches": "tweaks", "menu": "tab-menu:0"}[case])
            fk.click(vela.window, 300, 500)
            nap(0.5)
        first = vela.key(0x4B, 0x25)
        note(f"[{case}] avant : clavier={vela.holder()}, touche={first or 'non reçue'}")
        answered = {}
        for index in range(TRIES):
            if case == "deux":  # une fois l'une, une fois l'autre
                vela.click(pages[index % 2])
                # (la première touche après le clic se perd parfois, avec ou
                # sans départ : ce n'est pas ce qu'on mesure ici)
                first = vela.key(0x4B, 0x25) or vela.key(0x4B, 0x25) or answered.get(index % 2, "")
                answered[index % 2] = first
            left = away_and_back(vela, other, case, [0.05, 0.4, 1.5, 0.15][index % 4] if case == "vite" else 1.0)
            nap(0.7)
            holder, heard = vela.holder(), vela.key(0x4B, 0x25)
            if case in ("barre", "champ-recherche"):
                ok = holder == "interface" and not heard
            else:
                ok = f"dans={expected} focus=true" in heard and heard[0] == first[:1]
            ok = ok and left
            good += ok
            note(f"[{case}] retour {index + 1} : partie={left} clavier={holder} "
                 f"touche={heard or 'non reçue'} -> {'bon' if ok else 'PERDU'}")
        if case == "deux":
            good -= {line[0] for line in LOG if "touche" in line} != {"a", "b"}
            note(f"[{case}] pages qui ont répondu : {sorted({line[0] for line in LOG if 'touche' in line})}")
        marks = vela.trace.read_text(encoding="utf-8", errors="replace").count("clavier rendu")
        note(f"[{case}] « clavier rendu à la page » : {marks} fois")
    finally:
        vela.stop()
    return good == TRIES


def main():
    server = http.server.ThreadingHTTPServer(("127.0.0.1", PORT), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    desktop = user32.CreateDesktopW(DESKTOP, None, None, 0, 0x10000000, None)
    if not desktop or not user32.SetThreadDesktop(desktop):
        raise ctypes.WinError(ctypes.get_last_error())
    other = user32.CreateWindowExW(0, "STATIC", "Autre", 0x10CF0000, 50, 50, 400, 300, None, None, None, None)
    results = {case: play(case, other) for case in CASES}
    for case, ok in results.items():
        note(f"{case:8} {'bon' if ok else 'ECHEC'}")
    sys.stdout.flush()
    os._exit(0 if all(results.values()) else 1)


if __name__ == "__main__":
    main()
