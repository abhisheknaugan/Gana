"""Validate optional release policies against verified Gana packages."""
import json
from pathlib import Path
import unicodedata

from package_game import safe_name, unique_object, valid_platform, verify
from release_evidence import check_evidence, load_evidence, valid_check_id


def portable_key(name: str) -> str:
    return unicodedata.normalize("NFC", name).casefold()


def package_changes(previous: dict, current: dict) -> list[dict]:
    """Compare verified manifest records, including changes with equal byte sizes."""
    changes = []
    for name in sorted(previous.keys() | current.keys()):
        before, after = previous.get(name), current.get(name)
        if before is None:
            kind = "added"
        elif after is None:
            kind = "removed"
        elif before["sha256"] != after["sha256"]:
            kind = "modified"
        else:
            continue
        changes.append({"path": name, "kind": kind,
                        "before_sha256": before["sha256"] if before else None,
                        "after_sha256": after["sha256"] if after else None})
    return changes


def load_policy(path: Path) -> dict:
    """Read a strict, versioned policy. Unknown fields are usually spelling errors."""
    policy = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_object)
    fields = {"format", "platform", "require_player", "max_total_bytes",
              "max_file_bytes", "max_file_count", "max_growth_bytes", "max_changed_files",
              "max_changed_payload_bytes", "required_files",
              "forbidden_dirs", "required_sha256", "required_checks"}
    if not isinstance(policy, dict) or set(policy) - fields:
        raise ValueError("Unknown release policy fields")
    if type(policy.get("format")) is not int or policy["format"] != 1:
        raise ValueError("Unsupported release policy format")
    if not valid_platform(policy.get("platform")):
        raise ValueError("Invalid policy platform")
    if type(policy.get("require_player", False)) is not bool:
        raise ValueError("require_player must be a boolean")
    for key in ("max_total_bytes", "max_file_bytes", "max_file_count", "max_growth_bytes",
                "max_changed_files", "max_changed_payload_bytes"):
        if key in policy and (type(policy[key]) is not int or policy[key] < 0):
            raise ValueError(f"{key} must be a nonnegative integer")
    for key in ("required_files", "forbidden_dirs"):
        values = policy.get(key, [])
        if not isinstance(values, list) or any(not isinstance(v, str) for v in values):
            raise ValueError(f"{key} must be a list of package paths")
        for value in values:
            safe_name(value)
            if not value.startswith(("assets/", "bin/")) and value not in ("assets", "bin"):
                raise ValueError(f"Invalid policy path: {value}")
            if key == "required_files" and value in ("assets", "bin"):
                raise ValueError(f"Expected a file path: {value}")
        keys = [portable_key(value) for value in values] if key == "forbidden_dirs" else values
        if len(set(keys)) != len(keys):
            raise ValueError(f"Duplicate {key} paths")
    hashes = policy.get("required_sha256", {})
    if not isinstance(hashes, dict):
        raise ValueError("required_sha256 must map package paths to SHA-256 hashes")
    for name, digest in hashes.items():
        safe_name(name)
        if not name.startswith(("assets/", "bin/")):
            raise ValueError(f"Invalid policy path: {name}")
        if (not isinstance(digest, str) or len(digest) != 64
                or any(c not in "0123456789abcdef" for c in digest)):
            raise ValueError(f"Invalid SHA-256 for {name}")
    checks = policy.get("required_checks", [])
    if (not isinstance(checks, list) or any(not valid_check_id(check) for check in checks)
            or len(set(checks)) != len(checks)):
        raise ValueError("required_checks must contain unique check IDs")
    return policy


def check_policy(package: Path, policy: dict, baseline: Path | None = None,
                 explain_growth: bool = False, evidence: Path | None = None,
                 explain_changes: bool = False) -> dict:
    """Check an already validated policy. Verification never executes package contents."""
    manifest = verify(package)
    files = manifest["files"]
    total = sum(record["size"] for record in files.values())
    errors = []
    if evidence is not None:
        errors.extend(check_evidence(package, manifest["platform"], policy.get("required_checks", []),
                                     load_evidence(evidence)))
    elif policy.get("required_checks"):
        errors.append("Release test evidence is required")
    if manifest["platform"] != policy["platform"]:
        errors.append(f"Platform {manifest['platform']!r} differs from {policy['platform']!r}")
    if policy.get("require_player") and not manifest.get("entrypoint"):
        errors.append("Player entrypoint and scene are required")
    for key, actual in (("max_total_bytes", total), ("max_file_count", len(files))):
        if key in policy and actual > policy[key]:
            errors.append(f"{key} exceeded: {actual} > {policy[key]}")
    for name in sorted(policy.get("required_files", [])):
        if name not in files:
            errors.append(f"Missing required file: {name}")
    for name, digest in sorted(policy.get("required_sha256", {}).items()):
        if name not in files:
            errors.append(f"Missing pinned file: {name}")
        elif files[name]["sha256"] != digest:
            errors.append(f"SHA-256 differs for pinned file: {name}")
    for name, record in sorted(files.items()):
        if "max_file_bytes" in policy and record["size"] > policy["max_file_bytes"]:
            errors.append(f"File exceeds size limit: {name}")
        for directory in sorted(policy.get("forbidden_dirs", [])):
            if portable_key(name).startswith(portable_key(directory) + "/"):
                errors.append(f"Forbidden file: {name}")
                break
    growth = None
    changes = None
    content_changes = None
    changed_file_count = None
    changed_payload_bytes = None
    if baseline is not None:
        previous = verify(baseline)
        if previous["platform"] != manifest["platform"]:
            errors.append("Baseline platform differs from package platform")
        else:
            if explain_changes or "max_changed_files" in policy or "max_changed_payload_bytes" in policy:
                differences = package_changes(previous["files"], files)
                changed_file_count = len(differences)
                changed_payload_bytes = sum(files[c["path"]]["size"] for c in differences
                                            if c["kind"] != "removed")
                if explain_changes:
                    content_changes = differences
                if "max_changed_files" in policy and changed_file_count > policy["max_changed_files"]:
                    errors.append(f"max_changed_files exceeded: {changed_file_count} > {policy['max_changed_files']}")
                if ("max_changed_payload_bytes" in policy
                        and changed_payload_bytes > policy["max_changed_payload_bytes"]):
                    errors.append(f"max_changed_payload_bytes exceeded: {changed_payload_bytes} > {policy['max_changed_payload_bytes']}")
            growth = total - sum(record["size"] for record in previous["files"].values())
            if explain_growth:
                old = previous["files"]
                changes = []
                for name in old.keys() | files.keys():
                    before = old.get(name, {}).get("size", 0)
                    after = files.get(name, {}).get("size", 0)
                    if before != after:
                        changes.append({"path": name, "before_bytes": before,
                                        "after_bytes": after, "delta_bytes": after - before})
                changes.sort(key=lambda item: (-item["delta_bytes"], item["path"]))
            if "max_growth_bytes" in policy and growth > policy["max_growth_bytes"]:
                errors.append(f"max_growth_bytes exceeded: {growth} > {policy['max_growth_bytes']}")
    elif "max_growth_bytes" in policy:
        errors.append("A baseline package is required for max_growth_bytes")
    if baseline is None and "max_changed_files" in policy:
        errors.append("A baseline package is required for max_changed_files")
    if baseline is None and "max_changed_payload_bytes" in policy:
        errors.append("A baseline package is required for max_changed_payload_bytes")
    result = {"passed": not errors, "platform": manifest["platform"], "file_count": len(files),
              "total_bytes": total, "growth_bytes": growth, "errors": errors}
    if explain_growth:
        result["size_changes"] = changes
    if explain_changes:
        result["content_changes"] = content_changes
    if explain_changes or "max_changed_files" in policy or "max_changed_payload_bytes" in policy:
        result["changed_file_count"] = changed_file_count
    if explain_changes or "max_changed_payload_bytes" in policy:
        result["changed_payload_bytes"] = changed_payload_bytes
    return result
