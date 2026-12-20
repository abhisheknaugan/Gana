"""Generate the small, self-contained glTF character used by the editor preview."""
import base64
import json
import math
from pathlib import Path
import struct

data = bytearray()
views = []
accessors = []


def accessor(values, fmt, kind, component, bounds=False):
    while len(data) % 4:
        data.append(0)
    offset = len(data)
    for value in values:
        data.extend(struct.pack("<" + fmt, *value))
    views.append({"buffer": 0, "byteOffset": offset, "byteLength": len(data) - offset})
    entry = {"bufferView": len(views) - 1, "componentType": component,
             "count": len(values), "type": kind}
    if bounds:
        entry["min"] = [min(v[i] for v in values) for i in range(len(values[0]))]
        entry["max"] = [max(v[i] for v in values) for i in range(len(values[0]))]
    accessors.append(entry)
    return len(accessors) - 1


# Joint locations in bind space and their parent indices.
joints = [("Body", (0, 0, 0), None), ("Shoulder", (0, 1.35, 0), 0),
          ("Elbow", (0.7, 1.35, 0), 1), ("Head", (0, 1.65, 0), 0)]
boxes = [(0, (-0.35, 0, -0.2), (0.35, 1.5, 0.2)),
         (1, (0.15, 1.2, -0.15), (0.7, 1.5, 0.15)),
         (2, (0.7, 1.22, -0.13), (1.25, 1.48, 0.13)),
         (3, (-0.25, 1.62, -0.22), (0.25, 2.12, 0.22))]
positions, influences, weights, indices, morph = [], [], [], [], []
faces = [(0, 2, 1), (1, 2, 3), (4, 5, 6), (5, 7, 6),
         (0, 1, 4), (1, 5, 4), (2, 6, 3), (3, 6, 7),
         (0, 4, 2), (2, 4, 6), (1, 3, 5), (3, 7, 5)]
for joint, low, high in boxes:
    start = len(positions)
    for corner in range(8):
        positions.append(tuple((high if corner & (1 << axis) else low)[axis] for axis in range(3)))
        influences.append((joint, 0, 0, 0))
        weights.append((1, 0, 0, 0))
        morph.append((0, 0.12 if joint == 3 and corner & 2 else 0, 0))
    indices.extend((start + a, start + b, start + c) for a, b, c in faces)
position = accessor(positions, "3f", "VEC3", 5126, True)
joint_attr = accessor(influences, "4B", "VEC4", 5121)
weight_attr = accessor(weights, "4f", "VEC4", 5126)
index_attr = accessor([(i,) for face in indices for i in face], "H", "SCALAR", 5123)
shape = accessor(morph, "3f", "VEC3", 5126, True)
inverse = []
for _, p, _ in joints:
    inverse.append((1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, -p[0], -p[1], -p[2], 1))
bind = accessor(inverse, "16f", "MAT4", 5126)
times = accessor([(0,), (1,), (2,)], "f", "SCALAR", 5126, True)
rotations = accessor([(0, 0, math.sin(a / 2), math.cos(a / 2)) for a in (0, 1.1, 0)],
                     "4f", "VEC4", 5126)
shapes = accessor([(0,), (1,), (0,)], "f", "SCALAR", 5126)
nodes = []
for name, p, parent in joints:
    base = joints[parent][1] if parent is not None else (0, 0, 0)
    nodes.append({"name": name, "translation": [p[i] - base[i] for i in range(3)]})
for i in range(len(joints)):
    children = [j for j, (_, _, parent) in enumerate(joints) if parent == i]
    if children:
        nodes[i]["children"] = children
nodes.append({"name": "Character", "mesh": 0, "skin": 0})
doc = {
    "asset": {"version": "2.0", "generator": "Gana example generator"},
    "scene": 0, "scenes": [{"nodes": [0, 4]}], "nodes": nodes,
    "skins": [{"joints": list(range(4)), "inverseBindMatrices": bind}],
    "meshes": [{"extras": {"targetNames": ["Head stretch"]}, "weights": [0],
                "primitives": [{"attributes": {"POSITION": position, "JOINTS_0": joint_attr,
                                               "WEIGHTS_0": weight_attr},
                                "indices": index_attr, "targets": [{"POSITION": shape}]}]}],
    "animations": [{"name": "Arm raise", "samplers": [{"input": times, "output": rotations},
                                                         {"input": times, "output": shapes}],
                    "channels": [{"sampler": 0, "target": {"node": 1, "path": "rotation"}},
                                 {"sampler": 1, "target": {"node": 4, "path": "weights"}}]}],
    "bufferViews": views, "accessors": accessors,
    "buffers": [{"byteLength": len(data), "uri": "data:application/octet-stream;base64,"
                 + base64.b64encode(data).decode("ascii")}],
}
path = Path(__file__).resolve().parents[1] / "examples" / "assets" / "animated-character.gltf"
path.write_text(json.dumps(doc, indent=2) + "\n", encoding="utf-8")
