"""Fabrique le fichier de modèle de Vela (« vela-brain-1.bin ») à partir de
minishlab/potion-multilingual-128M (licence MIT).

    python -I convert.py <dossier du modèle> <fichier de sortie>

Le dossier contient `tokenizer.json` et `model.safetensors`, pris tels quels sur
Hugging Face (révision 73908c3438cf03b6a01bcb9611d62b23d0726f08). Seul numpy est
nécessaire. Le fichier produit ne contient que des données :

    « VELABRN1 », puis quatre u32 : nombre de jetons, dimension, bits, rang de [UNK]
    débuts des jetons (n + 1 u32), leurs octets à la suite (UTF-8, triés), bourrage à 4
    scores des jetons (n f32)
    lignes (n fois) : échelle f32, puis dimension / 2 octets (deux valeurs de 4 bits
    par octet, la première dans les bits faibles, chacune de 1 à 15 pour -7 à 7)

Les jetons sont triés par octets : le rang d'un jeton est son numéro.
"""
import hashlib
import json
import struct
import sys

import numpy as np

source, target = sys.argv[1], sys.argv[2]
vocab = json.load(open(f"{source}/tokenizer.json", encoding="utf-8"))["model"]["vocab"]
with open(f"{source}/model.safetensors", "rb") as file:
    size = struct.unpack("<Q", file.read(8))[0]
    header = json.loads(file.read(size))
entry = header["embeddings"]
count, dim = entry["shape"]
assert count == len(vocab) and dim % 2 == 0 and entry["dtype"] == "F32"
table = np.memmap(f"{source}/model.safetensors", dtype="<f4", mode="r", offset=8 + size + entry["data_offsets"][0], shape=(count, dim))

tokens = [token.encode("utf-8") for token, _ in vocab]
order = sorted(range(count), key=lambda index: tokens[index])
assert all(tokens[order[i]] < tokens[order[i + 1]] for i in range(count - 1)), "jetons en double"
unknown = next(rank for rank, index in enumerate(order) if tokens[index] == b"[UNK]")

with open(target, "wb") as out:
    out.write(b"VELABRN1" + struct.pack("<4I", count, dim, 4, unknown))
    starts, at = [], 0
    for index in order:
        starts.append(at)
        at += len(tokens[index])
    starts.append(at)
    out.write(np.asarray(starts, dtype="<u4").tobytes())
    out.write(b"".join(tokens[index] for index in order))
    out.write(b"\0" * (-at % 4))
    out.write(np.asarray([vocab[index][1] for index in order], dtype="<f4").tobytes())
    order = np.asarray(order)
    record = np.dtype([("scale", "<f4"), ("row", "u1", dim // 2)])
    for first in range(0, count, 20000):
        rows = np.asarray(table[order[first : first + 20000]], dtype=np.float32)
        scale = np.abs(rows).max(axis=1) / 7.0
        levels = np.where(scale[:, None] > 0, rows / np.maximum(scale[:, None], 1e-30), 0.0)
        levels = (np.clip(np.rint(levels), -7, 7) + 8).astype(np.uint8)
        block = np.zeros(len(rows), dtype=record)
        block["scale"] = scale
        block["row"] = levels[:, 0::2] | (levels[:, 1::2] << 4)
        out.write(block.tobytes())

digest = hashlib.sha256()
with open(target, "rb") as file:
    while chunk := file.read(1 << 20):
        digest.update(chunk)
    print(f"{file.tell()} octets, sha256 {digest.hexdigest()}")
