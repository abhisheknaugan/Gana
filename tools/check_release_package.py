"""Check a Gana release ZIP against an optional project policy."""
import argparse
import json
from pathlib import Path
import zipfile

from release_policy import check_policy, load_policy


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=Path)
    parser.add_argument("policy", type=Path)
    parser.add_argument("--baseline", type=Path, help="Previously verified release ZIP")
    parser.add_argument("--explain-growth", action="store_true", help="List per-file size changes")
    parser.add_argument("--explain-changes", action="store_true", help="List added, removed and modified files")
    parser.add_argument("--evidence", type=Path, help="Operator-supplied release test report")
    args = parser.parse_args()
    if args.explain_growth and args.baseline is None:
        parser.error("--explain-growth requires --baseline")
    if args.explain_changes and args.baseline is None:
        parser.error("--explain-changes requires --baseline")
    try:
        result = check_policy(args.package, load_policy(args.policy), args.baseline,
                              args.explain_growth, args.evidence, args.explain_changes)
    except (OSError, ValueError, zipfile.BadZipFile, RuntimeError) as error:
        parser.exit(2, f"Release check could not run: {error}\n")
    print(json.dumps(result, indent=2, sort_keys=True))
    return 0 if result["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
