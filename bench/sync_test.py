"""Essai de la synchronisation des comptes, avec deux « ordinateurs » (deux
dossiers de données) sur un même compte d'essai.

À faire avant : activer « Allow anonymous sign-ins » dans le projet Supabase
(Authentication > Sign In / Providers), et construire avec `--features
dev-tools`. À faire après : le recouper ; le compte d'essai est supprimé par
la dernière étape.

  python sync_test.py
"""

import json
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
OUT = HERE / "out"
A, B = OUT / "sync-a", OUT / "sync-b"


def run(data: Path, actions: str, wait: int) -> list[str]:
    """Lance Vela en arrière-plan sur ce dossier, joue les actions, rend ce
    que la trace dit du compte."""
    result = subprocess.run(
        [sys.executable, str(HERE / "shot.py"), "vela", f"{data.name}.png", "--wait", str(wait),
         "--env", f"VELA_DATA_DIR={data}", "--env", f"VELA_DEV_ACTIONS={actions}"],
        capture_output=True, text=True, encoding="utf-8", errors="replace")
    return [line.split("] ", 1)[-1] for line in (result.stdout + result.stderr).splitlines() if "compte :" in line]


def pinned(data: Path) -> list[str]:
    session = json.loads((data / "session.json").read_text(encoding="utf-8"))
    return [tab["home"] for tab in session["tabs"] if tab["kind"] != "normal"]


def theme(data: Path) -> str:
    return json.loads((data / "settings.json").read_text(encoding="utf-8"))["theme"]


def check(name: str, ok: bool, detail: object = "") -> None:
    print(("ok    " if ok else "ECHEC ") + name, detail if not ok else "")
    if not ok:
        sys.exit(1)


for folder in (A, B):
    shutil.rmtree(folder, ignore_errors=True)

run(A, "bar;type:example.com;enter;pin;theme:moka;sign-in-test", 15)
check("A se connecte et envoie", (A / "account.bin").exists() and len(pinned(A)) == 1, pinned(A))

B.mkdir(parents=True)
shutil.copy(A / "account.bin", B / "account.bin")
marks = run(B, "first-sync;bar;type:wikipedia.org;enter;pin", 18)
check("B reçoit l'onglet et le thème de A, puis envoie le sien", len(pinned(B)) == 2 and theme(B) == "moka", (marks, pinned(B)))

marks = run(A, "bar;type:iana.org;enter;pin;theme:noir", 18)
check("A, modifié entre-temps, fusionne avec B", len(pinned(A)) == 3 and theme(A) == "noir", (marks, pinned(A)))

marks = run(B, "peek", 14)
check("B reçoit la fusion", len(pinned(B)) == 3 and theme(B) == "noir", (marks, pinned(B)))

run(B, "delete-account", 9)
check("B supprime le compte", not (B / "account.bin").exists())

marks = run(A, "peek", 14)
check("A s'aperçoit que le compte n'existe plus", not (A / "account.bin").exists(), marks)
print("Synchronisation : tout est bon.")
