"""Count serialized scene bytes without loading or modifying the scene."""
import argparse
from collections import defaultdict
import heapq
import json
from pathlib import Path
import re

CHUNK = 64 * 1024
INLINE_LIMIT = 32 * 1024 * 1024
MESH_PARTS = {b"m": "materials", b"x": "textures", b"v": "vertices", b"t": "triangles"}


def records(stream):
    """Yield a bounded prefix and byte count for each physical line."""
    while first := stream.readline(CHUNK):
        size = len(first)
        while not first.endswith(b"\n"):
            first_part = stream.readline(CHUNK)
            if not first_part:
                break
            size += len(first_part)
            if first_part.endswith(b"\n"):
                break
        yield first[:512], size


def inspect_scene(path: Path, top: int = 10, include_meshes: bool = False) -> dict:
    if not 1 <= top <= 1000:
        raise ValueError("top must be between 1 and 1000")
    categories = defaultdict(int)
    largest = []
    current = None
    mesh_count = 0
    total = 0
    meshes_by_id = {}

    def finish_mesh():
        if current is None:
            return
        if include_meshes:
            mesh_id = current["id"]
            if not mesh_id.isdecimal() or mesh_id in meshes_by_id:
                raise ValueError("Invalid or duplicate mesh ID")
            if len(meshes_by_id) >= 100_000:
                raise ValueError("Too many mesh records for comparison")
            meshes_by_id[mesh_id] = {key: value for key, value in current.items()
                                     if key != "sequence"}
        # Sequence number makes equal sizes deterministic without comparing dicts.
        item = (current["bytes"], -current["sequence"], current.copy())
        if len(largest) < top:
            heapq.heappush(largest, item)
        elif item[:2] > largest[0][:2]:
            heapq.heapreplace(largest, item)

    with path.open("rb") as stream:
        lines = records(stream)
        header, size = next(lines, (b"", 0))
        match = re.fullmatch(rb"gana-scene ([0-9]+)\r?\n?", header)
        if not match or not 1 <= int(match[1]) <= 61:
            raise ValueError("Unsupported scene header")
        version = int(match[1])
        categories["header"] = size
        total += size
        for prefix, size in lines:
            total += size
            tag = prefix.split(None, 1)[0] if prefix.strip() else b""
            if tag == b"mesh":
                finish_mesh()
                mesh_count += 1
                fields = prefix.split()
                mesh_id = fields[1].decode("ascii", "replace") if len(fields) > 1 else "?"
                name = "?"
                if len(fields) > 2:
                    try:
                        name = bytes.fromhex(fields[2].decode("ascii")).decode("utf-8")
                    except (ValueError, UnicodeError):
                        pass
                current = {"id": mesh_id, "name": name, "bytes": 0, "sequence": mesh_count,
                           "parts": {part: 0 for part in MESH_PARTS.values()}}
                category = "meshes"
            elif current is not None and tag in MESH_PARTS:
                category = "meshes"
                current["parts"][MESH_PARTS[tag]] += size
            else:
                finish_mesh()
                current = None
                category = {b"terrain": "terrain", b"terrain-mesh": "terrain_mesh_references",
                            b"terrain-external": "external_terrain_references",
                            b"mesh-external": "external_mesh_references",
                            b"object": "objects"}.get(tag, "other")
            if current is not None and category == "meshes":
                current["bytes"] += size
            categories[category] += size
        finish_mesh()
    meshes = [entry[2] for entry in sorted(largest, key=lambda entry: entry[:2], reverse=True)]
    for mesh in meshes:
        del mesh["sequence"]
    result = {"version": version, "input_bytes": total, "inline_limit_bytes": INLINE_LIMIT,
              "headroom_bytes": INLINE_LIMIT - total, "category_bytes": dict(categories),
              "mesh_count": mesh_count, "largest_meshes": meshes}
    if include_meshes:
        result["meshes_by_id"] = meshes_by_id
    return result


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("scene", type=Path)
    parser.add_argument("--top", type=int, default=10)
    args = parser.parse_args()
    try:
        print(json.dumps(inspect_scene(args.scene, args.top), indent=2, sort_keys=True))
    except (OSError, ValueError) as error:
        parser.exit(2, f"Scene inspection failed: {error}\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
