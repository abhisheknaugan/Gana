"""Validate operator-supplied release test reports against a package identity."""
import json
from pathlib import Path
import re

from package_game import archive_sha256, unique_object, valid_platform, verify

CHECK_ID = re.compile(r"[a-z][a-z0-9_]{0,63}")


def valid_check_id(value: object) -> bool:
    return isinstance(value, str) and CHECK_ID.fullmatch(value) is not None


def load_evidence(path: Path) -> dict:
    report = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_object)
    fields = {"format", "platform", "machine", "archive_sha256", "checks"}
    if not isinstance(report, dict) or set(report) != fields:
        raise ValueError("Invalid release evidence fields")
    if type(report["format"]) is not int or report["format"] != 1:
        raise ValueError("Unsupported release evidence format")
    if not valid_platform(report["platform"]):
        raise ValueError("Invalid evidence platform")
    if not isinstance(report["machine"], str) or not report["machine"].strip():
        raise ValueError("Evidence requires a machine label")
    digest = report["archive_sha256"]
    if not isinstance(digest, str) or not re.fullmatch(r"[0-9a-f]{64}", digest):
        raise ValueError("Invalid evidence archive SHA-256")
    checks = report["checks"]
    if (not isinstance(checks, dict) or not checks
            or any(not valid_check_id(key) or value not in ("pass", "fail", "not_run")
                   for key, value in checks.items())):
        raise ValueError("Invalid evidence checks")
    return report


def check_evidence(package: Path, platform: str, required: list[str], report: dict) -> list[str]:
    """Check report consistency. This does not establish that a test actually ran."""
    errors = []
    if report["platform"] != platform:
        errors.append("Evidence platform differs from package platform")
    if report["archive_sha256"] != archive_sha256(package):
        errors.append("Evidence SHA-256 differs from package archive")
    for check in sorted(required):
        if report["checks"].get(check) != "pass":
            errors.append(f"Required evidence did not pass: {check}")
    return errors


def create_evidence(package: Path, platform: str, machine: str, checks: list[str],
                    destination: Path) -> None:
    """Create a new report with no checks marked as passed."""
    manifest = verify(package)
    if manifest["platform"] != platform:
        raise ValueError("Policy platform differs from package platform")
    if not isinstance(machine, str) or not machine.strip():
        raise ValueError("A machine label is required")
    if (not checks or any(not valid_check_id(check) for check in checks)
            or len(set(checks)) != len(checks)):
        raise ValueError("At least one unique check ID is required")
    report = {"format": 1, "platform": platform, "machine": machine,
              "archive_sha256": archive_sha256(package),
              "checks": {check: "not_run" for check in sorted(checks)}}
    with destination.open("x", encoding="utf-8") as stream:
        json.dump(report, stream, indent=2, sort_keys=True)
        stream.write("\n")
