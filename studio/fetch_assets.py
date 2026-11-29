"""Télécharge les ressources libres (CC0, Poly Haven) dont la scène du site a
besoin : le navire scanné et le ciel de nuit. À lancer une fois.

  python fetch_assets.py
"""
import json
import pathlib
import urllib.request

HERE = pathlib.Path(__file__).resolve().parent
ASSETS = HERE / "assets"
AGENT = {"User-Agent": "vela-site-studio"}


def get(url: str) -> bytes:
    return urllib.request.urlopen(urllib.request.Request(url, headers=AGENT), timeout=120).read()


def save(url: str, target: pathlib.Path, size: int | None = None) -> None:
    if target.exists() and (size is None or target.stat().st_size == size):
        return
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_bytes(get(url))
    print("ok", target.relative_to(ASSETS), target.stat().st_size, flush=True)


def model(name: str, resolution: str) -> None:
    files = json.loads(get(f"https://api.polyhaven.com/files/{name}"))
    main = files["gltf"][resolution]["gltf"]
    folder = ASSETS / name
    save(main["url"], folder / f"{name}_{resolution}.gltf", main["size"])
    for path, entry in main["include"].items():
        save(entry["url"], folder / path, entry["size"])


def hdri(name: str, resolution: str) -> None:
    files = json.loads(get(f"https://api.polyhaven.com/files/{name}"))
    entry = files["hdri"][resolution]["exr"]
    save(entry["url"], ASSETS / "sky" / f"{name}_{resolution}.exr", entry["size"])


hdri("kloppenheim_02_puresky", "4k")
model("ship_pinnace", "4k")
print("fini", flush=True)
