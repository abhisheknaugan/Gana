"""Audit checklist evidence locations without running engine tests."""
import argparse
import json
from pathlib import Path

from build_progress import ROOT, load_groups


def audit(groups, root=ROOT, details=False):
    result = {"verified": 0, "open": 0, "groups": []}
    lines = {}
    for group in groups:
        entry = {"id": group["id"], "verified": 0, "open": 0}
        checks = []
        for feature in group["features"]:
            for check in feature["checks"]:
                done = check["status"] == "done"
                key = "verified" if done else "open"
                entry[key] += 1
                result[key] += 1
                if details:
                    item = {"feature": feature["name"], "check": check["name"], "status": check["status"]}
                    if done:
                        path, symbol = check["evidence"].split("#", 1)
                        target = (root / path).resolve()
                        if not target.is_relative_to(root.resolve()):
                            raise ValueError("Evidence is outside the repository")
                        if target not in lines:
                            lines[target] = target.read_text(encoding="utf-8")
                        position = lines[target].find(symbol)
                        if position < 0:
                            raise ValueError(f"Evidence changed: {check['evidence']}")
                        item["evidence"] = {"path": path, "line": lines[target].count("\n", 0, position) + 1}
                    checks.append(item)
        if details:
            entry["checks"] = checks
        result["groups"].append(entry)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--group", help="Restrict the report to a group ID")
    parser.add_argument("--details", action="store_true", help="Include checks and evidence line numbers")
    args = parser.parse_args()
    try:
        groups = load_groups()
        if args.group:
            groups = [group for group in groups if group["id"] == args.group]
            if not groups:
                raise ValueError("Unknown group ID")
        print(json.dumps(audit(groups, details=args.details), indent=2))
    except (OSError, ValueError) as error:
        parser.exit(2, f"Error: {error}\n")


if __name__ == "__main__":
    main()
