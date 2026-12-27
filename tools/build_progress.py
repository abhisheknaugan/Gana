"""Build the progress page and README graphics from the reviewed check catalog."""
import argparse
import html
import json
from pathlib import Path
from urllib.parse import quote
import progress_graphics as graphics
import v1_tracking as v1
from strict_json import unique_keys

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / "docs/progress.json"
SITE = ROOT / "site"
LABELS = {"done": "Verified", "todo": "Open"}
REPO = "https://github.com/abhisheknaugan/Gana"


def nonempty_text(value):
    return isinstance(value, str) and bool(value.strip()) and value == value.strip()


def validate_groups(groups, root=ROOT):
    if not isinstance(groups, list) or not groups:
        raise ValueError("Expected a nonempty list of groups")
    ids = set()
    evidence_text = {}
    for group in groups:
        if not isinstance(group, dict):
            raise ValueError("Invalid group")
        key = group.get("id")
        if not nonempty_text(key) or not key.isascii() or not key.isalnum() or key in ids:
            raise ValueError(f"Invalid or duplicate group id: {key}")
        ids.add(key)
        if not nonempty_text(group.get("name")) or not nonempty_text(group.get("reference")):
            raise ValueError(f"Invalid group metadata: {key}")
        reference = (root / group["reference"]).resolve()
        if not reference.is_relative_to(root.resolve()) or not reference.is_file():
            raise ValueError(f"Missing reference for {key}")
        features = group.get("features")
        if not isinstance(features, list) or not features:
            raise ValueError(f"Empty group: {key}")
        names = set()
        for feature in features:
            if (not isinstance(feature, dict) or not nonempty_text(feature.get("name"))
                    or feature["name"] in names or not isinstance(feature.get("checks"), list)
                    or not feature["checks"]):
                raise ValueError(f"Invalid feature in {key}")
            names.add(feature["name"])
            labels = set()
            for check in feature["checks"]:
                if (not isinstance(check, dict) or not nonempty_text(check.get("name"))
                        or check["name"] in labels or not isinstance(check.get("status"), str)
                        or check["status"] not in LABELS):
                    raise ValueError(f"Invalid check in {key}")
                labels.add(check["name"])
                if check["status"] == "done":
                    evidence = check.get("evidence")
                    if not nonempty_text(evidence):
                        raise ValueError(f"Missing evidence: {check['name']}")
                    path, sep, symbol = evidence.partition("#")
                    target = (root / path).resolve()
                    if not sep or not symbol or not target.is_relative_to(root.resolve()) or not target.is_file():
                        raise ValueError(f"Missing evidence: {check['name']}")
                    if target not in evidence_text:
                        evidence_text[target] = target.read_text(encoding="utf-8")
                    if symbol not in evidence_text[target]:
                        raise ValueError(f"Evidence changed: {evidence}")
    return groups


def load_groups():
    groups = json.loads(SOURCE.read_text(encoding="utf-8"), object_pairs_hook=unique_keys)
    return validate_groups(groups)


def percent(items):
    return graphics.percent(items)


def evidence_url(evidence):
    path, separator, symbol = evidence.partition("#")
    if not separator or not path or not symbol:
        raise ValueError("Invalid evidence reference")
    return REPO + "/blob/main/" + quote(path, safe="/") + "#:~:text=" + quote(symbol, safe="")


def release_section(groups):
    release, routing = v1.load(groups)
    counts = v1.summary(release)
    total = sum(counts.values())
    anchors = {}
    for group in groups:
        index = 0
        for feature in group["features"]:
            anchors[group["id"], feature["name"]] = f'{group["id"]}-{index}'
            index += len(feature["checks"])
    rows = []
    complete = 0
    for requirement in release["requirements"]:
        gates = requirement["gates"]
        verified = sum(gate["status"] == "verified" for gate in gates)
        complete += verified == len(gates)
        status = ("Verified" if verified == len(gates) else
                  "In review" if any(g["status"] != "unassessed" for g in gates) else "Unassessed")
        checks = []
        for gate in gates:
            evidence = gate.get("evidence")
            link = ""
            if evidence:
                for record in evidence:
                    url = REPO + "/blob/main/" + quote(record["path"], safe="/")
                    link += (f' <a href="{html.escape(url, quote=True)}">'
                             f'{html.escape(record["target"])} evidence</a>')
            if gate.get("review"):
                path, _, anchor = gate["review"].partition("#")
                url = REPO + "/blob/main/" + quote(path, safe="/") + "#" + quote(anchor)
                link += f' <a href="{html.escape(url, quote=True)}">Review</a>'
            checks.append(f'<li><span>{html.escape(gate["name"])}</span> '
                          f'<em>{html.escape(gate["status"].title())}</em>{link}</li>')
        related = v1.related_features(groups, routing, requirement["id"])
        links = " · ".join(f'<a href="#{anchors[group, feature]}">{html.escape(feature)}</a>'
                           for group, feature in related)
        rows.append(f'<details class="release-card"><summary><b>{requirement["id"]} '
                    f'{html.escape(requirement["name"])}</b><span>{status} · {verified}/{len(gates)}</span>'
                    f'</summary><p class="hint">Targets {html.escape(", ".join(requirement["targets"]))}</p>'
                    f'<ul>{"".join(checks)}</ul><p class="hint">Related checklist areas '
                    f'{links or "None yet"}</p></details>')
    return f'''<section class="release-scope" aria-label="Version one release gates">
<h2>Version one release gates</h2>
<p>{complete}/{len(release["requirements"])} requirements verified · {counts["verified"]}/{total} acceptance gates verified</p>
<p class="hint">{counts["unassessed"]} unassessed · {counts["open"]} open. Gate verification requires end-to-end evidence. Related checklist areas provide context and do not certify release readiness.</p>
<p><a href="v1-scope.html">Release scope</a> · <a href="v1-release.json">Gate data</a> · <a href="v1-check-routing.json">Checklist routing</a></p>
{"".join(rows)}</section>'''


def render(groups):
    esc = html.escape
    items = [item for group in groups for item in graphics.checks(group)]
    done = sum(c["status"] == "done" for _, c in items)
    total = percent(items)
    cards = []
    for group in groups:
        entries = graphics.checks(group)
        rows = []
        for i, (feature, check) in enumerate(entries):
            status = check["status"]
            evidence = ""
            if status == "done":
                url = evidence_url(check["evidence"])
                evidence = f'<a class="evidence" href="{esc(url)}">Evidence</a>'
            rows.append(f'<li id="{group["id"]}-{i}" data-status="{status}" tabindex="-1">'
                        f'<i class="dot {status}"></i><span><small>{esc(feature)}</small>'
                        f'{esc(check["name"])}</span><em>{LABELS[status]}</em>{evidence}</li>')
        verified = sum(c["status"] == "done" for _, c in entries)
        cards.append(f'<details class="card" data-group="{esc(group["name"])}">'
                     f'<summary><b>{esc(group["name"])}</b><span>{verified}/{len(entries)} '
                     f'&middot; {percent(entries):g}%</span></summary><ul>{"".join(rows)}</ul></details>')
    return f'''<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Gana progress</title><link rel="stylesheet" href="progress.css"><script src="progress.js" defer></script></head>
<body><main>
<nav class="site-nav" aria-label="Project"><a href="guide.html">Documentation</a><a href="v1-scope.html">Version one scope</a><a href="progress.html" aria-current="page">Progress</a><a href="{REPO}">GitHub</a></nav>
<h1>Progress</h1>
{release_section(groups)}
<section class="check-summary" aria-label="Checklist summary">
<div class="check-summary-heading"><strong>Current checklist</strong><span>{total:g}%</span></div>
<progress aria-label="Verified checks" value="{done}" max="{len(items)}">{total:g}%</progress>
<p>{done} verified · {len(items) - done} open · {len(items)} total checks</p>
<p class="hint">Each check has equal weight. The catalog can grow, so this percentage can rise
when new verified checks are added even if the open count stays the same. It does not measure
completion of the Gana 1.0 release.</p>
</section>
<div class="badges">{graphics.badges(groups)}</div>
<p class="hint">Each square below represents a system. Colors show its checks. Square sizes are
equal across systems regardless of check count. Use the summary for the overall percentage.</p>
<div class="map">{graphics.feature_map(groups)}</div>
<details class="all-checks"><summary>Check details</summary>
<div class="filters"><label>Search <input id="search" type="search" placeholder="Find a system or check"></label>
<label>Status <select id="status"><option value="all">All statuses</option><option value="done">Verified</option>
<option value="todo">Open</option></select></label></div>
<p id="empty" hidden>No matching checks.</p><div class="cards">{"".join(cards)}</div></details>
<footer>Counts cover the current <a href="{REPO}/blob/main/docs/progress.json">check catalog</a>.
The catalog can grow as the engine develops. <a href="progress.json">Raw data</a> · <a href="{REPO}">Gana on GitHub</a></footer>
</main></body></html>
'''



def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    groups = load_groups()
    page = render(groups)
    release, _ = v1.load(groups)
    outputs = {
        SITE / "index.html": page,
        SITE / "progress.html": page,
        SITE / "progress.json": SOURCE.read_text(encoding="utf-8"),
        SITE / "v1-release.json": (ROOT / "docs/v1-release.json").read_text(encoding="utf-8"),
        SITE / "v1-check-routing.json": (ROOT / "docs/v1-check-routing.json").read_text(encoding="utf-8"),
        ROOT / "docs/status-badges.svg": graphics.badges(groups),
        ROOT / "docs/v1-status.svg": graphics.release_badge(v1.summary(release)),
        ROOT / "docs/status-map.svg": graphics.feature_map(groups),
    }
    if not args.check:
        SITE.mkdir(exist_ok=True)
    for path, content in outputs.items():
        if args.check:
            if not path.exists() or path.read_text(encoding="utf-8") != content:
                raise SystemExit(f"{path.name} is stale; run python tools/build_progress.py")
        else:
            path.write_text(content, encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
