"""Check a declared set of local terrain bundles against explicit limits."""
import argparse
import json
import math
from pathlib import Path
import sys

from strict_json import unique_keys
from terrain_bundle_audit import audit_bundle
from terrain_bundle_channels import validate_channels
from terrain_bundle_seams import inspect_seams


def load_suite(path):
    path = Path(path).resolve()
    data = json.loads(path.read_text(encoding="utf-8-sig"), object_pairs_hook=unique_keys)
    if not isinstance(data, dict) or set(data) != {"bundles"}:
        raise ValueError("Expected a bundles list")
    bundles = data["bundles"]
    if not isinstance(bundles, list) or not 1 <= len(bundles) <= 256:
        raise ValueError("Expected between 1 and 256 bundles")
    names = set()
    allowed = {"name", "path", "seams", "paint", "normal_tolerance_degrees", "require_rectangle", "objects",
               "max_referenced_bytes", "max_retained_bytes", "max_samples", "max_documents", "validate_channels"}
    for bundle in bundles:
        if not isinstance(bundle, dict) or set(bundle) - allowed:
            raise ValueError("Invalid bundle configuration")
        name, relative = bundle.get("name"), bundle.get("path")
        if not isinstance(name, str) or not name.strip() or name in names:
            raise ValueError("Missing or duplicate bundle name")
        names.add(name)
        if not isinstance(relative, str) or not relative or Path(relative).is_absolute():
            raise ValueError(f"Expected a relative bundle path: {name}")
        target = (path.parent / relative).resolve()
        if not target.is_relative_to(path.parent):
            raise ValueError(f"Bundle path leaves the suite directory: {name}")
        for key in ("seams", "paint", "require_rectangle", "validate_channels"):
            if key in bundle and type(bundle[key]) is not bool:
                raise ValueError(f"Invalid {key}: {name}")
        if (bundle.get("require_rectangle") or bundle.get("paint") or "objects" in bundle
                or "normal_tolerance_degrees" in bundle) and not bundle.get("seams"):
            raise ValueError(f"Seam options require seams: {name}")
        if "normal_tolerance_degrees" in bundle:
            value = bundle["normal_tolerance_degrees"]
            if type(value) not in (int, float) or not math.isfinite(value) or not 0 <= value <= 180:
                raise ValueError(f"Invalid normal tolerance: {name}")
        if "objects" in bundle:
            ids = bundle["objects"]
            if (not isinstance(ids, list) or not ids or len(ids) > 256
                    or any(type(i) is not int or not 0 < i < 2**64 for i in ids)
                    or len(set(ids)) != len(ids)):
                raise ValueError(f"Invalid object selection: {name}")
        for key in ("max_referenced_bytes", "max_retained_bytes", "max_samples", "max_documents"):
            if key in bundle and (type(bundle[key]) is not int or bundle[key] < 0):
                raise ValueError(f"Invalid {key}: {name}")
    return path.parent, bundles


def check_suite(path):
    root, bundles = load_suite(path)
    results = []
    for bundle in bundles:
        result = {"name": bundle["name"], "failures": []}
        try:
            target = (root / bundle["path"]).resolve()
            if not target.is_relative_to(root):
                raise ValueError("Bundle path leaves the suite directory")
            audit = audit_bundle(target)
            if bundle.get("validate_channels"):
                result["channels"] = validate_channels(target, audit)
            result["referenced_bytes"] = sum(t.size for t in audit.terrains)
            result["retained_bytes"] = audit.retained_bytes
            result["samples"] = sum(t.width * t.depth for t in audit.terrains)
            result["documents"] = len(audit.terrains)
            for key in ("referenced_bytes", "retained_bytes", "samples", "documents"):
                limit = bundle.get("max_" + key)
                if limit is not None and result[key] > limit:
                    result["failures"].append(f"{key} exceeds {limit}")
            if bundle.get("seams"):
                seams = inspect_seams(target, bundle.get("objects"), audit, include_paint=bundle.get("paint", False),
                                      include_normals="normal_tolerance_degrees" in bundle,
                                      normal_tolerance=bundle.get("normal_tolerance_degrees", 0.01))
                result["seams"] = seams
                if seams["mismatched_samples"]:
                    result["failures"].append("Shared terrain heights differ")
                if seams.get("paint", {}).get("mismatched_samples"):
                    result["failures"].append("Shared terrain paint weights differ")
                if seams.get("normals", {}).get("mismatched_samples"):
                    result["failures"].append("Tile-local terrain normals exceed tolerance")
                if bundle.get("require_rectangle") and seams["missing_cells"]:
                    result["failures"].append("Terrain selection has missing grid cells")
        except (OSError, ValueError, OverflowError) as error:
            result["failures"].append(str(error))
        results.append(result)
    return results


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("suite", help="JSON suite file")
    args = parser.parse_args(argv)
    try:
        results = check_suite(args.suite)
    except (OSError, ValueError, OverflowError) as error:
        print(f"Invalid terrain suite: {error}", file=sys.stderr)
        return 2
    print(json.dumps(results, indent=2, allow_nan=False))
    return 1 if any(result["failures"] for result in results) else 0


if __name__ == "__main__":
    sys.exit(main())
