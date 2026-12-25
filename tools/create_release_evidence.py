"""Create a blank operator release report for a verified package."""
import argparse
from pathlib import Path
import zipfile

from release_evidence import create_evidence
from release_policy import load_policy


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=Path)
    parser.add_argument("policy", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--machine", required=True, help="Operator-assigned machine label")
    args = parser.parse_args()
    try:
        policy = load_policy(args.policy)
        create_evidence(args.package, policy["platform"], args.machine,
                        policy.get("required_checks", []), args.output)
    except (OSError, ValueError, zipfile.BadZipFile, RuntimeError) as error:
        parser.exit(2, f"Could not create evidence report: {error}\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
