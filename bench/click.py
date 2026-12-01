"""Clique dans la fenêtre gpui d'un prototype sans toucher à la vraie souris :
les messages de souris sont postés à la fenêtre, qui peut rester hors écran.

  python click.py <pid> <x> <y>      (coordonnées dans la zone cliente)
  python click.py drag <pid> x1 y1 x2 y2 [hold]   (un glisser : appui, mouvements, relâchement ; `hold` le garde enfoncé)
"""

import ctypes
import ctypes.wintypes as wt
import sys
import time

user32 = ctypes.WinDLL("user32", use_last_error=True)
user32.SetProcessDPIAware()
user32.PostMessageW.argtypes = [wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM]
WNDENUMPROC = ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP, MK_LBUTTON = 0x0200, 0x0201, 0x0202, 0x0001


def main_window(pid):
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


def click(pid, x, y):
    hwnd = main_window(pid)
    if not hwnd:
        sys.exit("pas de fenêtre")
    position = (y << 16) | (x & 0xFFFF)
    user32.PostMessageW(hwnd, WM_MOUSEMOVE, 0, position)
    time.sleep(0.15)
    user32.PostMessageW(hwnd, WM_LBUTTONDOWN, MK_LBUTTON, position)
    time.sleep(0.05)
    user32.PostMessageW(hwnd, WM_LBUTTONUP, 0, position)


def drag(pid, x1, y1, x2, y2, hold=False, steps=15):
    hwnd = main_window(pid)
    if not hwnd:
        sys.exit("pas de fenêtre")
    at = lambda x, y: (int(y) << 16) | (int(x) & 0xFFFF)
    user32.PostMessageW(hwnd, WM_MOUSEMOVE, 0, at(x1, y1))
    time.sleep(0.15)
    user32.PostMessageW(hwnd, WM_LBUTTONDOWN, MK_LBUTTON, at(x1, y1))
    time.sleep(0.05)
    for i in range(1, steps + 1):
        x, y = x1 + (x2 - x1) * i / steps, y1 + (y2 - y1) * i / steps
        user32.PostMessageW(hwnd, WM_MOUSEMOVE, MK_LBUTTON, at(x, y))
        time.sleep(0.015)
    time.sleep(0.05)
    if not hold:
        user32.PostMessageW(hwnd, WM_LBUTTONUP, 0, at(x2, y2))


if __name__ == "__main__":
    if sys.argv[1] == "drag":
        drag(int(sys.argv[2]), *map(int, sys.argv[3:7]), hold=sys.argv[7:] == ["hold"])
        sys.exit()
    click(int(sys.argv[1]), int(sys.argv[2]), int(sys.argv[3]))
