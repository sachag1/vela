"""Installe uBlock Origin Lite dans les données de Vela.

Télécharge la version « edge » depuis le dépôt officiel
(github.com/uBlockOrigin/uBOL-home), vérifie l'archive et l'extrait dans
`%LOCALAPPDATA%\\Vela\\Extensions\\ublock-origin-lite`. Vela charge au démarrage
toute extension décompressée qu'il trouve dans `Extensions`.

  python install_ublock.py [version]      (défaut : 2026.1127.1828)

Pour mettre à jour : relancer avec la nouvelle version, Vela fermé.
"""

import hashlib
import io
import json
import os
import sys
import urllib.request
import zipfile
from pathlib import Path

VERSION = sys.argv[1] if len(sys.argv) > 1 else "2026.1127.1828"
URL = f"https://github.com/uBlockOrigin/uBOL-home/releases/download/{VERSION}/uBOLite_{VERSION}.edge.zip"
TARGET = Path(os.environ["LOCALAPPDATA"]) / "Vela" / "Extensions" / "ublock-origin-lite"


def main():
    with urllib.request.urlopen(URL, timeout=120) as response:
        data = response.read()
    # L'empreinte que GitHub publie pour ce fichier doit être celle du fichier reçu.
    api = f"https://api.github.com/repos/uBlockOrigin/uBOL-home/releases/tags/{VERSION}"
    with urllib.request.urlopen(urllib.request.Request(api, headers={"User-Agent": "vela-browser"}), timeout=60) as response:
        release = json.loads(response.read())
    expected = next((asset.get("digest") for asset in release["assets"] if asset["name"] == URL.rsplit("/", 1)[1]), None)
    found = "sha256:" + hashlib.sha256(data).hexdigest()
    if not expected or expected != found:
        raise SystemExit(f"archive refusée : empreinte {found}, attendue {expected}")
    archive = zipfile.ZipFile(io.BytesIO(data))
    names = archive.namelist()
    # Aucun fichier ne doit pouvoir sortir du dossier d'extraction.
    if any(name.startswith(("/", "\\")) or ".." in Path(name).parts or ":" in name for name in names):
        raise SystemExit("archive refusée : chemins douteux")
    manifest = json.loads(archive.read("manifest.json"))
    # Le nom est traduit : il se lit dans les messages de l'extension.
    name = manifest.get("name", "")
    if name.startswith("__MSG_"):
        messages = json.loads(archive.read("_locales/en/messages.json"))
        name = messages.get(name.strip("_").removeprefix("MSG_"), {}).get("message", name)
    if manifest.get("manifest_version") != 3 or "uBlock Origin Lite" not in name:
        raise SystemExit(f"archive refusée : ce n'est pas uBlock Origin Lite ({name})")
    manifest["name"] = name
    TARGET.mkdir(parents=True, exist_ok=True)
    archive.extractall(TARGET)
    print(f"téléchargé : {len(data) / 1e6:.1f} Mo depuis {URL}")
    print(f"extension : {manifest['name']} {manifest['version']} (manifeste v{manifest['manifest_version']})")
    print(f"fichiers : {len(names)}, extraits dans {TARGET}")
    print("permissions :", manifest.get("permissions"))
    print("hôtes :", manifest.get("host_permissions"), "| facultatifs :", manifest.get("optional_host_permissions"))


if __name__ == "__main__":
    main()
