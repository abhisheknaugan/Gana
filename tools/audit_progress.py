"""Audit checklist evidence locations without running engine tests."""
import argparse
import json
from pathlib import Path

from build_progress import ROOT, load_groups


def audit(groups, root=ROOT, details=False):
    result = {"verified": 0, "open": 0, "groups": []}
    lines = {}
    matches = {}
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
                            lines[target] = target.read_text(encoding="utf-8").splitlines()
                        key = (target, symbol)
                        if key not in matches:
                            matches[key] = [
                                number for number, line in enumerate(lines[target], 1)
                                if symbol in line
                            ]
                        matching_lines = matches[key]
                        if not matching_lines:
                            raise ValueError(f"Evidence changed: {check['evidence']}")
                        item["evidence"] = {
                            "path": path, "line": matching_lines[0],
                            "matching_lines": matching_lines,
                        }
                    checks.append(item)
        if details:
            entry["checks"] = checks
        result["groups"].append(entry)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--group", help="Restrict the report to a group ID")
    parser.add_argument("--details", action="store_true", help="Include checks and evidence line numbers")
    parser.add_argument("--ambiguous-only", action="store_true",
                        help="Report evidence matching more than one source line")
    args = parser.parse_args()
    try:
        groups = load_groups()
        if args.group:
            groups = [group for group in groups if group["id"] == args.group]
            if not groups:
                raise ValueError("Unknown group ID")
        report = audit(groups, details=args.details or args.ambiguous_only)
        if args.ambiguous_only:
            report = [
                {"group": group["id"], **check}
                for group in report["groups"] for check in group["checks"]
                if len(check.get("evidence", {}).get("matching_lines", [])) > 1
            ]
        print(json.dumps(report, indent=2))
    except (OSError, ValueError) as error:
        parser.exit(2, f"Error: {error}\n")


if __name__ == "__main__":
    main()
