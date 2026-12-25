"""Compare serialized scene sizes and mesh records without modifying either file."""
import argparse
import json
from pathlib import Path

from inspect_scene_bytes import inspect_scene


def compare_scenes(before: Path, after: Path, top: int = 10) -> dict:
    old = inspect_scene(before, top, include_meshes=True)
    new = inspect_scene(after, top, include_meshes=True)
    a, b = old["meshes_by_id"], new["meshes_by_id"]
    changes = []
    for mesh_id in a.keys() | b.keys():
        previous, current = a.get(mesh_id), b.get(mesh_id)
        old_size = previous["bytes"] if previous else 0
        new_size = current["bytes"] if current else 0
        if previous and current and previous == current:
            continue
        changes.append({"id": mesh_id, "name": (current or previous)["name"],
                        "status": "added" if previous is None else "removed" if current is None else "changed",
                        "before_bytes": old_size, "after_bytes": new_size,
                        "delta_bytes": new_size - old_size})
    changes.sort(key=lambda item: (-abs(item["delta_bytes"]), item["id"]))
    categories = {key: new["category_bytes"].get(key, 0) - old["category_bytes"].get(key, 0)
                  for key in sorted(old["category_bytes"].keys() | new["category_bytes"].keys())}
    return {"before_bytes": old["input_bytes"], "after_bytes": new["input_bytes"],
            "delta_bytes": new["input_bytes"] - old["input_bytes"],
            "versions": [old["version"], new["version"]], "category_deltas": categories,
            "mesh_change_count": len(changes), "largest_mesh_changes": changes[:top]}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--top", type=int, default=10)
    args = parser.parse_args()
    try:
        print(json.dumps(compare_scenes(args.before, args.after, args.top), indent=2, sort_keys=True))
    except (OSError, ValueError) as error:
        parser.exit(2, f"Scene comparison failed: {error}\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
