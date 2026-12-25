"""Compare terrain revisions and object placements in two read-only Gana bundles."""
import argparse
from dataclasses import asdict, dataclass
import json
from pathlib import Path
import sys

from terrain_bundle_audit import (
    MAX_MANIFEST_BYTES, audit_bundle, fingerprint, read_regular, unsigned,
)
from terrain_bundle_seams import f32


@dataclass(frozen=True)
class Placement:
    mesh: int
    parent: int
    transform: tuple


def snapshot(directory):
    directory = Path(directory)
    audit = audit_bundle(directory)
    raw = read_regular(directory / "scene.gana-scene", MAX_MANIFEST_BYTES)
    if fingerprint(raw) != audit.manifest_fingerprint:
        raise ValueError("Scene manifest changed during comparison")
    meshes = {entry.mesh: entry.fingerprint for entry in audit.terrains}
    objects = {}
    seen = set()
    for line in raw.decode("utf-8").splitlines():
        if not line.startswith("object "):
            continue
        fields = line.split()
        if len(fields) < 14:
            raise ValueError("Invalid scene object record")
        object_id, parent, mesh = map(unsigned, fields[1:4])
        if object_id in seen:
            raise ValueError("Duplicate scene object ID")
        seen.add(object_id)
        if mesh in meshes:
            objects[object_id] = Placement(mesh, parent, tuple(map(f32, fields[5:14])))
    return audit, meshes, objects


def compare(before, after):
    old_audit, old_meshes, old_objects = snapshot(before)
    new_audit, new_meshes, new_objects = snapshot(after)

    def changes(old, new):
        return {
            "added": sorted(new.keys() - old.keys()),
            "removed": sorted(old.keys() - new.keys()),
            "changed": [
                {"id": key, "before": asdict(old[key]) if isinstance(old[key], Placement) else old[key],
                 "after": asdict(new[key]) if isinstance(new[key], Placement) else new[key]}
                for key in sorted(old.keys() & new.keys()) if old[key] != new[key]
            ],
        }

    return {
        "terrain_revisions": changes(old_meshes, new_meshes),
        "terrain_placements": changes(old_objects, new_objects),
        "referenced_bytes_delta": sum(t.size for t in new_audit.terrains) - sum(t.size for t in old_audit.terrains),
        "retained_bytes_delta": new_audit.retained_bytes - old_audit.retained_bytes,
    }


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before")
    parser.add_argument("after")
    parser.add_argument("--fail-on-change", action="store_true", help="Exit 1 if terrain revisions or placements differ")
    args = parser.parse_args(argv)
    try:
        result = compare(args.before, args.after)
    except (OSError, ValueError, OverflowError) as error:
        print(f"Terrain comparison failed: {error}", file=sys.stderr)
        return 2
    print(json.dumps(result, indent=2, allow_nan=False))
    changed = any(values for category in ("terrain_revisions", "terrain_placements")
                  for values in result[category].values())
    return 1 if args.fail_on_change and changed else 0


if __name__ == "__main__":
    sys.exit(main())
