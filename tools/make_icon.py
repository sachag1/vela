"""Dessine le logo de Vela et l'écrit en .ico (toutes les tailles de Windows)
et en .png.

Vela, c'est la constellation des Voiles : deux voiles claires et une coque,
sur une tuile presque noire. Tout est tracé ici, en Python pur, pour que le
logo se régénère sans aucun outil de dessin.

  python make_icon.py        ->  app/assets/vela.ico, app/assets/vela.png
"""

import math
import struct
import zlib
from pathlib import Path

ASSETS = Path(__file__).resolve().parent.parent / "app" / "assets"
UNIT = 256.0  # le dessin est décrit dans un carré de 256


def quadratic(start, control, end, steps=28):
    points = []
    for index in range(1, steps + 1):
        t = index / steps
        a = (1 - t) * (1 - t)
        b = 2 * (1 - t) * t
        c = t * t
        points.append((a * start[0] + b * control[0] + c * end[0],
                       a * start[1] + b * control[1] + c * end[1]))
    return points


# La grand-voile : un guindant droit le long du mât, une chute bombée.
MAIN = [(133, 46)] + quadratic((133, 46), (188, 96), (202, 176)) + [(133, 176)]
# Le foc : devant le mât, plus petit.
JIB = [(119, 74), (119, 176), (58, 176)] + quadratic((58, 176), (74, 122), (119, 74))
# La coque : un croissant.
HULL = [(50, 192)] + quadratic((50, 192), (128, 232), (206, 192)) + quadratic((206, 192), (128, 208), (50, 192))


def coverage(polygon, size, lines=8):
    """Part de chaque pixel couverte par le polygone (0 à 1)."""
    scale = size / UNIT
    points = [(x * scale, y * scale) for x, y in polygon]
    grid = [[0.0] * size for _ in range(size)]
    for row in range(size * lines):
        y = (row + 0.5) / lines
        crossings = []
        for index, (x0, y0) in enumerate(points):
            x1, y1 = points[(index + 1) % len(points)]
            if (y0 <= y < y1) or (y1 <= y < y0):
                crossings.append(x0 + (y - y0) * (x1 - x0) / (y1 - y0))
        crossings.sort()
        target = grid[row // lines]
        for left, right in zip(crossings[0::2], crossings[1::2]):
            left, right = max(left, 0.0), min(right, float(size))
            for px in range(int(left), min(int(math.ceil(right)), size)):
                target[px] += max(0.0, min(right, px + 1) - max(left, px)) / lines
    return grid


def tile(size):
    """La tuile : un carré aux coins très arrondis, et la distance à son bord."""
    scale = size / UNIT
    half, radius = 120 * scale, 56 * scale
    center = size / 2
    cover = [[0.0] * size for _ in range(size)]
    depth = [[0.0] * size for _ in range(size)]
    for y in range(size):
        for x in range(size):
            qx = abs(x + 0.5 - center) - half + radius
            qy = abs(y + 0.5 - center) - half + radius
            distance = math.hypot(max(qx, 0), max(qy, 0)) + min(max(qx, qy), 0) - radius
            cover[y][x] = max(0.0, min(1.0, 0.5 - distance))
            depth[y][x] = -distance
    return cover, depth


def lerp(a, b, t):
    return tuple(a[i] + (b[i] - a[i]) * t for i in range(3))


def render(size):
    """L'image en RGBA non prémultiplié, ligne par ligne."""
    cover, depth = tile(size)
    main, jib, hull = (coverage(shape, size) for shape in (MAIN, JIB, HULL))
    scale = size / UNIT
    rows = []
    for y in range(size):
        t = y / max(size - 1, 1)
        row = bytearray()
        for x in range(size):
            # la tuile : gris presque noir, un rien plus clair en haut
            color = lerp((0.150, 0.150, 0.160), (0.062, 0.062, 0.068), t)
            # un filet de lumière sur son bord, plus vif en haut
            rim = max(0.0, 1.0 - depth[y][x] / (1.6 * scale)) if depth[y][x] > 0 else 0.0
            color = lerp(color, (1, 1, 1), rim * (0.20 - 0.14 * t))
            # la coque, puis les voiles
            color = lerp(color, (0.50, 0.50, 0.54), hull[y][x])
            color = lerp(color, lerp((0.86, 0.86, 0.88), (0.60, 0.60, 0.64), t), jib[y][x])
            color = lerp(color, lerp((1.0, 1.0, 1.0), (0.80, 0.80, 0.83), t), main[y][x])
            row += bytes(int(max(0.0, min(1.0, channel)) * 255 + 0.5) for channel in color)
            row.append(int(cover[y][x] * 255 + 0.5))
        rows.append(bytes(row))
    return rows


def png(size, rows):
    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    raw = b"".join(b"\x00" + row for row in rows)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def bitmap(size, rows):
    """Une entrée d'icône au format DIB : BGRA de bas en haut, puis le masque."""
    header = struct.pack("<IiiHHIIiiII", 40, size, size * 2, 1, 32, 0, 0, 0, 0, 0, 0)
    pixels = bytearray()
    for row in reversed(rows):
        for index in range(0, len(row), 4):
            r, g, b, a = row[index:index + 4]
            pixels += bytes((b, g, r, a))
    mask_row = b"\x00" * (((size + 31) // 32) * 4)
    return header + bytes(pixels) + mask_row * size


def main():
    ASSETS.mkdir(parents=True, exist_ok=True)
    entries = []
    for size in (16, 20, 24, 32, 40, 48, 64, 128, 256):
        rows = render(size)
        if size == 256:
            data = png(size, rows)
            (ASSETS / "vela.png").write_bytes(data)
        else:
            data = bitmap(size, rows)
        entries.append((size, data))
    directory = struct.pack("<HHH", 0, 1, len(entries))
    offset = 6 + 16 * len(entries)
    body = b""
    for size, data in entries:
        directory += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(data), offset)
        offset += len(data)
        body += data
    (ASSETS / "vela.ico").write_bytes(directory + body)
    print(f"écrit {ASSETS / 'vela.ico'} ({len(directory + body) // 1024} Ko) et vela.png")


if __name__ == "__main__":
    main()
