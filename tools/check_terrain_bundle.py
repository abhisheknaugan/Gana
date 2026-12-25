"""Audit a Gana scene bundle without modifying it or running the engine."""
import argparse
from dataclasses import asdict
import json
import sys

from terrain_bundle_audit import audit_bundle
from terrain_bundle_seams import inspect_seams


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", help="Directory containing scene.gana-scene")
    parser.add_argument("--seams", action="store_true", help="Inspect aligned terrain height borders")
    parser.add_argument("--object", type=int, action="append", help="Terrain object ID for seam inspection")
    parser.add_argument("--require-rectangle", action="store_true", help="Fail if the selected tiles leave gaps")
    parser.add_argument("--json", action="store_true", help="Print a machine-readable report")
    args = parser.parse_args(argv)
    if (args.object or args.require_rectangle) and not args.seams:
        parser.error("--object and --require-rectangle require --seams")
    try:
        audit = audit_bundle(args.bundle)
        seams = inspect_seams(args.bundle, args.object, audit) if args.seams else None
    except (OSError, ValueError, OverflowError) as error:
        print(f"Terrain bundle audit failed: {error}", file=sys.stderr)
        return 2
    if args.json:
        print(json.dumps({"bundle": asdict(audit), "seams": seams}, indent=2, allow_nan=False))
    else:
        print(f"Manifest: {audit.manifest_bytes} bytes")
        print(f"Referenced terrain: {len(audit.terrains)} documents, {sum(t.size for t in audit.terrains)} bytes")
        print(f"Retained terrain: {audit.retained_documents} documents, {audit.retained_bytes} bytes")
        print(f"Other entries: {audit.other_entries}")
        if seams is not None:
            print(f"Shared samples: {seams['shared_samples']}, mismatches: {seams['mismatched_samples']}, "
                  f"maximum difference: {seams['max_height_difference']}")
            print(f"Affected objects: {seams['affected_objects']}")
            print(f"Missing grid cells: {seams['missing_cells']} of {seams['bounding_cells']}")
            print(f"Edge-connected groups: {seams['edge_connected_groups']}")
    return 1 if seams and (seams["mismatched_samples"] or (args.require_rectangle and seams["missing_cells"])) else 0


if __name__ == "__main__":
    sys.exit(main())
