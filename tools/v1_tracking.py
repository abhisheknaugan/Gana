"""Validate the version-one release gates and their checklist routing."""
import argparse
from datetime import date
import json
import hashlib
from pathlib import Path
import re

from strict_json import unique_keys

ROOT = Path(__file__).resolve().parents[1]
STATUSES = ("unassessed", "open", "verified")
TARGETS = {"windows-editor", "windows-runtime", "linux-runtime", "macos-runtime", "linux-server"}


def read_json(path):
    return json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_keys)


def text(value):
    return isinstance(value, str) and bool(value.strip()) and value == value.strip()


def scope_requirements(root=ROOT):
    source = (root / "docs/v1-scope.md").read_text(encoding="utf-8")
    rows = re.findall(r"^\| (V1-\d{2}) \| ([^|]+) \|", source, re.MULTILINE)
    if not rows or len(dict(rows)) != len(rows):
        raise ValueError("Missing or duplicate V1 scope IDs")
    return dict(rows)


def scope_digest(root=ROOT):
    return hashlib.sha256((root / "docs/v1-scope.md").read_text(encoding="utf-8").encode()).hexdigest()


def validate(release, routing, groups, root=ROOT):
    requirements = scope_requirements(root)
    if not isinstance(release, dict) or release.get("format") != 1:
        raise ValueError("Unsupported V1 release catalog")
    scope_hash = scope_digest(root)
    if release.get("scope_sha256") != scope_hash:
        raise ValueError("V1 scope changed. Review release gates and update scope_sha256")
    entries = release.get("requirements")
    if not isinstance(entries, list) or not entries:
        raise ValueError("Missing V1 requirements")
    seen = set()
    gate_ids = set()
    for entry in entries:
        key = entry.get("id")
        if key not in requirements or key in seen or entry.get("name") != requirements[key]:
            raise ValueError(f"Invalid or stale V1 requirement {key}")
        seen.add(key)
        targets = entry.get("targets")
        if (not isinstance(targets, list) or not targets or any(not isinstance(t, str) or t not in TARGETS for t in targets)
                or len(targets) != len(set(targets))):
            raise ValueError(f"Invalid release targets for {key}")
        gates = entry.get("gates")
        if not isinstance(gates, list) or not gates:
            raise ValueError(f"Missing gates for {key}")
        for gate in gates:
            ident = gate.get("id")
            if (not isinstance(ident, str) or not re.fullmatch(re.escape(key) + r"-G\d{2}", ident)
                    or ident in gate_ids or not text(gate.get("name"))
                    or gate.get("status") not in STATUSES):
                raise ValueError(f"Invalid gate for {key}: {ident}")
            gate_ids.add(ident)
            evidence = gate.get("evidence")
            if gate["status"] == "verified":
                if not isinstance(evidence, list) or not evidence:
                    raise ValueError(f"Verified gate needs reproducible evidence: {ident}")
                covered = set()
                for record in evidence:
                    if not isinstance(record, dict) or not all(text(record.get(field))
                            for field in ("path", "command", "target", "date")):
                        raise ValueError(f"Invalid evidence for {ident}")
                    path = Path(record["path"])
                    target = (root / path).resolve()
                    if path.is_absolute() or ".." in path.parts or not target.is_relative_to(root.resolve()) or not target.is_file():
                        raise ValueError(f"Missing or external evidence for {ident}")
                    if not re.fullmatch(r"\d{4}-\d{2}-\d{2}", record["date"]):
                        raise ValueError(f"Invalid evidence date for {ident}")
                    date.fromisoformat(record["date"])
                    if record["target"] in covered:
                        raise ValueError(f"Duplicate evidence target for {ident}")
                    covered.add(record["target"])
                if covered != set(targets):
                    raise ValueError(f"Evidence must cover all declared targets for {ident}")
            elif evidence is not None:
                raise ValueError(f"Unverified gate must not carry verified evidence: {ident}")
            if gate["status"] == "open" or "review" in gate:
                review = gate.get("review")
                if not text(review):
                    raise ValueError(f"Open gate needs a review reference: {ident}")
                path, separator, anchor = review.partition("#")
                relative = Path(path)
                target = (root / relative).resolve()
                if (not separator or relative.is_absolute() or ".." in relative.parts
                        or not target.is_relative_to(root.resolve()) or not target.is_file()
                        or anchor != key.lower()
                        or f"## {key}" not in target.read_text(encoding="utf-8")):
                    raise ValueError(f"Invalid review reference for {ident}")
    if seen != set(requirements):
        raise ValueError(f"Untracked V1 requirements: {sorted(set(requirements) - seen)}")
    if not isinstance(routing, dict) or set(routing) != {g["id"] for g in groups}:
        raise ValueError("V1 routing must cover every checklist group")
    routed = set()
    for group in groups:
        features = routing[group["id"]]
        if not isinstance(features, dict) or set(features) != {f["name"] for f in group["features"]}:
            raise ValueError(f"V1 routing must cover every feature in {group['id']}")
        for feature, ids in features.items():
            if (not isinstance(ids, list) or not ids or any(not isinstance(i, str) or i not in requirements
                                                          for i in ids) or len(ids) != len(set(ids))):
                raise ValueError(f"Invalid V1 routing: {group['id']} / {feature}")
            routed.update(ids)
    if routed != set(requirements):
        raise ValueError(f"V1 requirements without related checklist areas: {sorted(set(requirements) - routed)}")
    return release, routing


def load(groups, root=ROOT):
    return validate(read_json(root / "docs/v1-release.json"),
                    read_json(root / "docs/v1-check-routing.json"), groups, root)


def summary(release):
    gates = [gate for entry in release["requirements"] for gate in entry["gates"]]
    return {status: sum(gate["status"] == status for gate in gates) for status in STATUSES}


def related_features(groups, routing, requirement):
    return [(group["id"], feature["name"]) for group in groups for feature in group["features"]
            if requirement in routing[group["id"]][feature["name"]]]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scope-hash", action="store_true", help="Print the digest for reviewed scope updates")
    parser.add_argument("--requirement", help="Show gates for one V1 requirement")
    parser.add_argument("--check", action="store_true", help="Validate the release catalog and checklist routing")
    args = parser.parse_args()
    if args.scope_hash:
        print(scope_digest())
        return
    from build_progress import load_groups
    groups = load_groups()
    release, routing = load(groups)
    if args.check:
        return
    entries = release["requirements"]
    if args.requirement:
        entries = [entry for entry in entries if entry["id"] == args.requirement]
        if not entries:
            parser.error("Unknown requirement")
    print(json.dumps({"gates": summary(release), "requirements": [
        {**entry, "related_features": related_features(groups, routing, entry["id"])} for entry in entries
    ]}, indent=2))


if __name__ == "__main__":
    main()
