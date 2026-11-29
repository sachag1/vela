"""La finition des images du site : ce que fait un objectif et une pellicule.

Part du rendu linéaire en haute dynamique (EXR) et applique, dans l'ordre :
la refermeture de la boucle, l'éblouissement des lumières fortes, le halo
rouge de la pellicule, le vignettage, la courbe de tons (AgX), l'étalonnage
et le grain. Tourne dans le Python de Blender (lecture des EXR, numpy).

  blender -b -P finish.py -- --still out/test.exr out/test.png
  blender -b -P finish.py -- --shot out/arrival        (-> out/arrival/final/0001.png …)
"""
import argparse
import pathlib
import sys

import bpy
import numpy as np

LOOP, BLEND = 120, 24

parser = argparse.ArgumentParser()
parser.add_argument("--still", nargs=2)
parser.add_argument("--shot")
parser.add_argument("--exposure", type=float, default=1.45, help="en diaphragmes")
parser.add_argument("--only", default="", help="images de la boucle à sortir, ex. 1,2,120")
args = parser.parse_args(sys.argv[sys.argv.index("--") + 1:])


def load(path):
    image = bpy.data.images.load(str(path))
    width, height = image.size
    flat = np.empty(width * height * 4, dtype=np.float32)
    image.pixels.foreach_get(flat)
    bpy.data.images.remove(image)
    return flat.reshape(height, width, 4)[::-1, :, :3].copy()   # lignes de haut en bas


def save(rgb, path):
    height, width, _ = rgb.shape
    image = bpy.data.images.new("sortie", width, height, alpha=False)
    flat = np.ones((height, width, 4), dtype=np.float32)
    flat[..., :3] = rgb[::-1]
    image.pixels.foreach_set(flat.ravel())
    image.filepath_raw = str(path)
    image.file_format = "PNG"
    image.save()
    bpy.data.images.remove(image)


LUMA = np.array([0.2126, 0.7152, 0.0722], dtype=np.float32)


def glow(image):
    """L'éblouissement : la lumière forte se répand dans l'objectif.

    Une somme de flous gaussiens de plus en plus larges, calculée d'un coup
    dans le domaine des fréquences."""
    height, width, _ = image.shape
    unit = height / 1080
    luma = image @ LUMA
    # Seules les lumières vraiment fortes éblouissent (lune, reflets, lanternes).
    knee = np.clip((luma - 0.55) / 1.6, 0, 1)
    bright = image * (knee * knee * (3 - 2 * knee))[..., None]
    pad = int(160 * unit)
    padded = np.pad(bright, ((pad, pad), (pad, pad), (0, 0)), mode="reflect")
    fy = np.fft.fftfreq(padded.shape[0])[:, None]
    fx = np.fft.rfftfreq(padded.shape[1])[None, :]
    radius2 = fx * fx + fy * fy

    def kernel(parts):
        total = np.zeros_like(radius2)
        for sigma, weight in parts:
            total += weight * np.exp(-2 * np.pi ** 2 * (sigma * unit) ** 2 * radius2)
        return total

    wide = kernel(((2.2, 0.20), (7, 0.22), (20, 0.24), (55, 0.20), (130, 0.14)))
    film = kernel(((3.0, 1.0),))
    out = np.empty_like(image)
    for channel, tint in enumerate((1.0, 0.36, 0.14)):   # halo de pellicule : rouge orangé, serré
        spectrum = np.fft.rfft2(padded[..., channel])
        bloom = np.fft.irfft2(spectrum * wide, s=padded.shape[:2])[pad:-pad, pad:-pad]
        halation = np.fft.irfft2(spectrum * film, s=padded.shape[:2])[pad:-pad, pad:-pad]
        out[..., channel] = image[..., channel] + 0.60 * bloom + 0.05 * tint * halation
    return np.maximum(out, 0)


def vignette(image):
    height, width, _ = image.shape
    y = (np.arange(height, dtype=np.float32) - height / 2) / (width / 2)
    x = (np.arange(width, dtype=np.float32) - width / 2) / (width / 2)
    distance2 = x[None, :] ** 2 + y[:, None] ** 2
    return image * (1.0 / (1.0 + 0.30 * distance2) ** 2)[..., None]


AGX = np.array([[0.842479062253094, 0.0423282422610123, 0.0423756549057051],
                [0.0784335999999992, 0.878468636469772, 0.0784336],
                [0.0792237451477643, 0.0791661274605434, 0.879142973793104]], dtype=np.float64)
AGX_INVERSE = np.linalg.inv(AGX)


def tones(image):
    """La courbe de tons AgX : les hautes lumières se désaturent au lieu de saturer."""
    value = np.maximum(image.astype(np.float64) @ AGX.T, 1e-10)
    low, high = -12.47393, 4.026069
    x = np.clip((np.log2(value) - low) / (high - low), 0, 1)
    x2 = x * x
    x4 = x2 * x2
    x = 15.5 * x4 * x2 - 40.14 * x4 * x + 31.96 * x4 - 6.868 * x2 * x + 0.4298 * x2 + 0.1191 * x - 0.00232
    # Le rendu : un peu plus de contraste et de couleur que la courbe neutre.
    luma = (x @ LUMA.astype(np.float64))[..., None]
    x = np.power(np.maximum(x, 0), 1.30)
    x = luma ** 1.30 + 1.18 * (x - luma ** 1.30)
    return np.clip(x @ AGX_INVERSE.T, 0, 1).astype(np.float32)


def grade(image):
    """L'étalonnage, sur l'image prête à l'affichage : ombres froides,
    lumières à peine réchauffées, noirs profonds sans être bouchés."""
    luma = (image @ LUMA)[..., None]
    shadows = (1 - luma) ** 2
    cool = np.array([0.90, 1.00, 1.09], dtype=np.float32)
    warm = np.array([1.03, 1.00, 0.96], dtype=np.float32)
    image = image * (1 + shadows * (cool - 1) + (luma ** 2) * (warm - 1))
    image = 0.010 + image * 0.990
    return np.clip(image, 0, 1)


def grain(image, seed):
    """Le grain : il vit dans les tons moyens et sombres, et empêche les
    dégradés du ciel de se découper en bandes une fois en 8 bits."""
    generator = np.random.default_rng(seed)
    height, width, _ = image.shape
    noise = generator.normal(0, 1, (height, width, 1)).astype(np.float32)
    colour = generator.normal(0, 1, (height, width, 3)).astype(np.float32)
    luma = (image @ LUMA)[..., None]
    amount = 0.016 * (1 - 0.6 * luma)
    image = image + amount * (0.8 * noise + 0.35 * colour)
    dither = generator.uniform(-0.5, 0.5, image.shape).astype(np.float32) / 255
    return np.clip(np.round((image + dither) * 255) / 255, 0, 1)


def finish(linear, seed):
    image = glow(linear * 2 ** args.exposure)
    image = vignette(image)
    image = grade(tones(image))
    return grain(image, seed)


if args.still:
    save(finish(load(pathlib.Path(args.still[0]).resolve()), 1), pathlib.Path(args.still[1]).resolve())
else:
    folder = pathlib.Path(args.shot).resolve()
    final = folder / "final"
    final.mkdir(exist_ok=True)
    wanted = [int(v) for v in args.only.split(",")] if args.only else range(1, LOOP + 1)
    for index in wanted:
        target = final / f"{index:04d}.png"
        if target.exists() and not args.only:
            continue
        frame = load(folder / f"f{index:04d}.exr")
        if index <= BLEND:
            # La mer ne revient pas d'elle-même à son point de départ : les
            # premières images sont fondues avec celles qui suivent la boucle.
            weight = (index - 0.5) / BLEND
            frame = weight * frame + (1 - weight) * load(folder / f"f{LOOP + index:04d}.exr")
        save(finish(frame, index), target)
        print("FINI", index, flush=True)
print("TERMINE")
