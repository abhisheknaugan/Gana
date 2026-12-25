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
    args = parser.parse_args()
    try:
        result = check_policy(args.package, load_policy(args.policy), args.baseline)
    except (OSError, ValueError, zipfile.BadZipFile, RuntimeError) as error:
        parser.exit(2, f"Release check could not run: {error}\n")
    print(json.dumps(result, indent=2, sort_keys=True))
    return 0 if result["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
