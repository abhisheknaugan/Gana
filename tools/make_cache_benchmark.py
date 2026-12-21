"""Generate repeatable local cache benchmark inputs. No third-party modules required."""
import argparse
import json
from pathlib import Path
import random
import struct
import zlib

parser = argparse.ArgumentParser()
parser.add_argument("output", type=Path)
out = parser.parse_args().output
out.mkdir(parents=True, exist_ok=True)

n = 150
vertices = b"".join(struct.pack("<fff", float(x), 0., float(z))
                    for z in range(n) for x in range(n))
indices = b"".join(struct.pack("<III", z*n+x, z*n+x+n, z*n+x+1)
                   + struct.pack("<III", z*n+x+1, z*n+x+n, z*n+x+n+1)
                   for z in range(n-1) for x in range(n-1))
(out / "grid.bin").write_bytes(vertices + indices)
grid = {
    "asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [0]}],
    "nodes": [{"mesh": 0}],
    "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "indices": 1}]}],
    "buffers": [{"byteLength": len(vertices)+len(indices), "uri": "grid.bin"}],
    "bufferViews": [{"buffer": 0, "byteOffset": 0, "byteLength": len(vertices)},
                    {"buffer": 0, "byteOffset": len(vertices), "byteLength": len(indices)}],
    "accessors": [{"bufferView": 0, "componentType": 5126, "count": n*n, "type": "VEC3"},
                  {"bufferView": 1, "componentType": 5125, "count": len(indices)//4, "type": "SCALAR"}],
}
(out / "grid.gltf").write_text(json.dumps(grid), encoding="utf-8")
with (out / "grid.obj").open("w", encoding="utf-8", newline="\n") as obj:
    for z in range(n):
        for x in range(n):
            obj.write(f"v {x} 0 {z}\n")
    for z in range(n-1):
        for x in range(n-1):
            a = z*n+x+1
            obj.write(f"f {a} {a+n} {a+n+1} {a+1}\n")

def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind+data) & 0xffffffff)

n = 1024
rng = random.Random(42)
raw = b"".join(b"\0" + rng.randbytes(n*4) for _ in range(n))
png = (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", n, n, 8, 6, 0, 0, 0))
       + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b""))
(out / "texture.png").write_bytes(png)
example = Path(__file__).resolve().parents[1] / "examples/assets/textured-quad.gltf"
texture = json.loads(example.read_text(encoding="utf-8"))
texture["images"][0]["uri"] = "texture.png"
(out / "texture.gltf").write_text(json.dumps(texture), encoding="utf-8")
