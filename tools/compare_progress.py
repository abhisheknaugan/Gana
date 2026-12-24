"""Explain checklist changes between two catalog snapshots."""
import argparse
import json
from pathlib import Path

from build_progress import LABELS, nonempty_text, unique_keys


def index_catalog(groups):
    if not isinstance(groups, list) or not groups:
        raise ValueError("Expected a nonempty catalog")
    checks = {}
    group_ids = set()
    for group in groups:
        if not isinstance(group, dict) or not nonempty_text(group.get("id")):
            raise ValueError("Invalid group")
        key = group["id"]
        if key in group_ids:
            raise ValueError("Duplicate group")
        group_ids.add(key)
        features = group.get("features")
        if not isinstance(features, list) or not features:
            raise ValueError("Invalid features")
        for feature in features:
            if not isinstance(feature, dict) or not nonempty_text(feature.get("name")):
                raise ValueError("Invalid feature")
            entries = feature.get("checks")
            if not isinstance(entries, list) or not entries:
                raise ValueError("Invalid checks")
            for check in entries:
                if (not isinstance(check, dict) or not nonempty_text(check.get("name"))
                        or not isinstance(check.get("status"), str) or check["status"] not in LABELS):
                    raise ValueError("Invalid check")
                identity = (key, feature["name"], check["name"])
                if identity in checks:
                    raise ValueError("Duplicate check")
                evidence = check.get("evidence")
                if evidence is not None and not nonempty_text(evidence):
                    raise ValueError("Invalid evidence")
                checks[identity] = {"status": check["status"], "evidence": evidence}
    return checks


def compare_catalogs(before, after):
    old, new = index_catalog(before), index_catalog(after)
    def record(key, **values):
        return {"group": key[0], "feature": key[1], "check": key[2], **values}
    def totals(index):
        return {"verified": sum(item["status"] == "done" for item in index.values()), "total": len(index)}
    common = sorted(old.keys() & new.keys())
    return {
        "before": totals(old), "after": totals(new),
        "added": [record(key, status=new[key]["status"]) for key in sorted(new.keys() - old.keys())],
        "removed": [record(key, status=old[key]["status"]) for key in sorted(old.keys() - new.keys())],
        "status_changed": [record(key, before=old[key]["status"], after=new[key]["status"])
                           for key in common if old[key]["status"] != new[key]["status"]],
        "evidence_changed": [record(key, before=old[key]["evidence"], after=new[key]["evidence"])
                             for key in common if old[key]["evidence"] != new[key]["evidence"]],
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    args = parser.parse_args()
    try:
        def read(path):
            return json.loads(path.read_text(encoding="utf-8-sig"), object_pairs_hook=unique_keys)
        print(json.dumps(compare_catalogs(read(args.before), read(args.after)), indent=2))
    except (OSError, ValueError) as error:
        parser.exit(2, f"Error: {error}\n")


if __name__ == "__main__":
    main()
