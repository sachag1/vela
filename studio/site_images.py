"""Prépare les images du site à partir des vraies captures de Vela
(docs/screenshots) : conversions en WebP et recadrages sur les panneaux.

  python site_images.py
"""
import pathlib
import shutil

from PIL import Image

ROOT = pathlib.Path(__file__).resolve().parent.parent
SHOTS = ROOT / "docs" / "screenshots"
SITE = ROOT / "site"
IMG = SITE / "img"
IMG.mkdir(parents=True, exist_ok=True)
(SITE / "fonts").mkdir(exist_ok=True)


def dark(pixel):
    return sum(pixel[:3]) < 210


def panel(image):
    """La boîte du panneau sombre posé au milieu de la capture : on part de
    son centre et on s'étend tant que la ligne (ou la colonne) reste sombre en
    majorité, ce que le texte clair du panneau ne change pas."""
    width, height = image.size
    pixels = image.load()
    cx = width // 2
    cy = next(y for y in range(height // 6, height) if dark(pixels[cx, y]) and dark(pixels[cx, y + 12])) + 14

    def row_dark(y, x0, x1):
        return sum(dark(pixels[x, y]) for x in range(x0, x1)) > 0.6 * (x1 - x0)

    def column_dark(x, y0, y1):
        return sum(dark(pixels[x, y]) for y in range(y0, y1)) > 0.6 * (y1 - y0)

    left = next(x for x in range(cx, 0, -1) if not dark(pixels[x, cy])) + 1
    right = next(x for x in range(cx, width) if not dark(pixels[x, cy]))
    top = next(y for y in range(cy, 0, -1) if not row_dark(y, left, right)) + 1
    bottom = next(y for y in range(cy, height) if not row_dark(y, left, right))
    left = next(x for x in range(cx, 0, -1) if not column_dark(x, top, bottom)) + 1
    right = next(x for x in range(cx, width) if not column_dark(x, top, bottom))
    return left, top, right, bottom


def webp(image, name, quality=90):
    image.save(IMG / name, "WEBP", quality=quality, method=6)
    print(name, image.size, (IMG / name).stat().st_size)


for name in ("page", "sidebar"):
    webp(Image.open(SHOTS / f"{name}.png").convert("RGB"), f"{name}.webp")

for name, target in (("command-bar", "command-bar"), ("settings", "settings"), ("settings-privacy", "privacy")):
    image = Image.open(SHOTS / f"{name}.png").convert("RGB")
    box = panel(image)
    print(name, "panneau", box)
    webp(image.crop(box), f"{target}.webp", quality=92)

# Le logo de l'appli, pour l'icône de l'onglet.
logo = Image.open(ROOT / "app" / "assets" / "vela.png").convert("RGBA")
logo.resize((192, 192), Image.LANCZOS).save(IMG / "icon-192.png")
logo.resize((64, 64), Image.LANCZOS).save(IMG / "favicon.png")

for font in ("Geist-Regular.ttf", "Geist-Medium.ttf", "Geist-SemiBold.ttf"):
    shutil.copy(ROOT / "app" / "assets" / "fonts" / font, SITE / "fonts" / font)
print("ok")
