"""Audit a Gana scene bundle without modifying it or running the engine."""
import argparse
from dataclasses import asdict
import json
import sys

from terrain_bundle_audit import audit_bundle
from terrain_bundle_channels import validate_channels
from terrain_bundle_seams import inspect_seams


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", help="Directory containing scene.gana-scene")
    parser.add_argument("--seams", action="store_true", help="Inspect aligned terrain height borders")
    parser.add_argument("--channels", action="store_true", help="Validate height, paint and layer data")
    parser.add_argument("--paint", action="store_true", help="Also inspect shared layer weights")
    parser.add_argument("--normals", action="store_true", help="Estimate tile-local normal differences")
    parser.add_argument("--normal-tolerance", type=float, help="Allowed normal difference in degrees, default 0.01")
    parser.add_argument("--object", type=int, action="append", help="Terrain object ID for seam inspection")
    parser.add_argument("--require-rectangle", action="store_true", help="Fail if the selected tiles leave gaps")
    parser.add_argument("--max-findings", type=int, default=0, help="Include up to 1000 mismatched sample locations")
    parser.add_argument("--json", action="store_true", help="Print a machine-readable report")
    args = parser.parse_args(argv)
    if not 0 <= args.max_findings <= 1000:
        parser.error("--max-findings must be between 0 and 1000")
    if (args.object or args.require_rectangle or args.max_findings or args.paint or args.normals) and not args.seams:
        parser.error("--object, --require-rectangle, --max-findings, --paint and --normals require --seams")
    if args.normal_tolerance is not None and not args.normals:
        parser.error("--normal-tolerance requires --normals")
    if args.normal_tolerance is not None and not 0 <= args.normal_tolerance <= 180:
        parser.error("--normal-tolerance must be between 0 and 180")
    try:
        audit = audit_bundle(args.bundle)
        channels = validate_channels(args.bundle, audit) if args.channels else None
        seams = (inspect_seams(args.bundle, args.object, audit, args.max_findings, args.paint,
                               args.normals, 0.01 if args.normal_tolerance is None else args.normal_tolerance)
                 if args.seams else None)
    except (OSError, ValueError, OverflowError) as error:
        print(f"Terrain bundle audit failed: {error}", file=sys.stderr)
        return 2
    if args.json:
        print(json.dumps({"bundle": asdict(audit), "seams": seams, "channels": channels}, indent=2, allow_nan=False))
    else:
        print(f"Manifest: {audit.manifest_bytes} bytes")
        print(f"Referenced terrain: {len(audit.terrains)} documents, {sum(t.size for t in audit.terrains)} bytes")
        print(f"Retained terrain: {audit.retained_documents} documents, {audit.retained_bytes} bytes")
        print(f"Other entries: {audit.other_entries}")
        if channels is not None:
            print(f"Validated channels: {channels['documents']} documents, {channels['samples']} samples")
        if seams is not None:
            print(f"Shared samples: {seams['shared_samples']}, mismatches: {seams['mismatched_samples']}, "
                  f"maximum difference: {seams['max_height_difference']}")
            print(f"Affected objects: {seams['affected_objects']}")
            print(f"Missing grid cells: {seams['missing_cells']} of {seams['bounding_cells']}")
            print(f"Edge-connected groups: {seams['edge_connected_groups']}")
            for finding in seams.get("findings", []):
                print(f"Mismatch at {finding['world_xz']}: {finding['heights']}")
            if seams.get("findings_truncated"):
                print("Additional mismatches omitted.")
            if "paint" in seams:
                print(f"Paint mismatches: {seams['paint']['mismatched_samples']}, "
                      f"affected objects: {seams['paint']['affected_objects']}")
                for finding in seams["paint"].get("findings", []):
                    print(f"Paint mismatch at {finding['world_xz']}: {finding['weights']}")
            if "normals" in seams:
                normals = seams["normals"]
                print(f"Normal differences: {normals['mismatched_samples']}, "
                      f"maximum angle: {normals['max_angle_degrees']:.4f} degrees")
                for finding in normals.get("findings", []):
                    print(f"Normal difference at {finding['world_xz']}: {finding['angle_degrees']:.4f} degrees")
    return 1 if seams and (seams["mismatched_samples"] or (args.require_rectangle and seams["missing_cells"])
                           or seams.get("paint", {}).get("mismatched_samples", 0)
                           or seams.get("normals", {}).get("mismatched_samples", 0)) else 0


if __name__ == "__main__":
    sys.exit(main())
