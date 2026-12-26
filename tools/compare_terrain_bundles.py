"""Compare terrain revisions and object placements in two read-only Gana bundles."""
import argparse
from dataclasses import asdict, dataclass
import json
from pathlib import Path
import sys

from terrain_channel_comparison import compare_channels
from terrain_bundle_audit import (
    MAX_MANIFEST_BYTES, audit_bundle, fingerprint, read_regular, unsigned,
)
from terrain_bundle_seams import f32, inspect_seams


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


def compare_seams(before, after, objects=None, paint=False, normals=False, normal_tolerance=0.01):
    def metrics(directory):
        report = inspect_seams(directory, objects, include_paint=paint, include_normals=normals,
                               normal_tolerance=normal_tolerance)
        result = {key: report[key] for key in ("mismatched_samples", "max_height_difference", "missing_cells")}
        result["edge_connected_groups"] = len(report["edge_connected_groups"])
        if paint:
            result["paint_mismatched_samples"] = report["paint"]["mismatched_samples"]
        if normals:
            result["normal_mismatched_samples"] = report["normals"]["mismatched_samples"]
            result["max_normal_angle_degrees"] = report["normals"]["max_angle_degrees"]
        return result

    old, new = metrics(before), metrics(after)
    return {
        "before": old, "after": new,
        "increased": [key for key in old if new[key] > old[key] + 1e-9],
    }


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before")
    parser.add_argument("after")
    parser.add_argument("--fail-on-change", action="store_true", help="Exit 1 if terrain revisions or placements differ")
    parser.add_argument("--channels", action="store_true", help="Compare decoded channels of revised terrain documents")
    parser.add_argument("--seams", action="store_true", help="Compare seam and coverage metrics")
    parser.add_argument("--paint", action="store_true", help="Include paint weights in seam comparison")
    parser.add_argument("--normals", action="store_true", help="Include estimated normal differences")
    parser.add_argument("--normal-tolerance", type=float, help="Normal difference tolerance in degrees")
    parser.add_argument("--object", type=int, action="append", help="Select the same object IDs in both bundles")
    parser.add_argument("--fail-on-regression", action="store_true", help="Exit 1 if a seam metric increases")
    args = parser.parse_args(argv)
    if (args.paint or args.normals or args.object or args.fail_on_regression) and not args.seams:
        parser.error("Seam comparison options require --seams")
    if args.normal_tolerance is not None and not args.normals:
        parser.error("--normal-tolerance requires --normals")
    try:
        result = compare(args.before, args.after)
        if args.channels:
            result["channels"] = compare_channels(args.before, args.after)
        if args.seams:
            result["seams"] = compare_seams(args.before, args.after, args.object, args.paint, args.normals,
                                            0.01 if args.normal_tolerance is None else args.normal_tolerance)
    except (OSError, ValueError, OverflowError) as error:
        print(f"Terrain comparison failed: {error}", file=sys.stderr)
        return 2
    print(json.dumps(result, indent=2, allow_nan=False))
    changed = any(values for category in ("terrain_revisions", "terrain_placements")
                  for values in result[category].values())
    regression = bool(result.get("seams", {}).get("increased"))
    return 1 if (args.fail_on_change and changed) or (args.fail_on_regression and regression) else 0


if __name__ == "__main__":
    sys.exit(main())
