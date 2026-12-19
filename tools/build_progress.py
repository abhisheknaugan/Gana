"""Build the progress page and README graphics from the reviewed check catalog."""
import argparse
import html
import json
from pathlib import Path
import progress_graphics as graphics

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / "docs/progress.json"
SITE = ROOT / "site"
LABELS = {"done": "Verified", "todo": "Open"}
REPO = "https://github.com/abhisheknaugan/Gana"


def load_groups():
    groups = json.loads(SOURCE.read_text(encoding="utf-8"))
    if not isinstance(groups, list) or not groups:
        raise ValueError("Expected a nonempty list of groups")
    ids = set()
    for group in groups:
        key = group["id"]
        if not key.isalnum() or key in ids:
            raise ValueError(f"Invalid or duplicate group id: {key}")
        ids.add(key)
        reference = (ROOT / group["reference"]).resolve()
        if not reference.is_relative_to(ROOT) or not reference.is_file():
            raise ValueError(f"Missing reference for {key}")
        names = set()
        if not group["features"]:
            raise ValueError(f"Empty group: {key}")
        for feature in group["features"]:
            if not feature["name"] or feature["name"] in names or not feature["checks"]:
                raise ValueError(f"Invalid feature in {key}")
            names.add(feature["name"])
            labels = set()
            for check in feature["checks"]:
                if not check["name"] or check["name"] in labels or check["status"] not in LABELS:
                    raise ValueError(f"Invalid check in {key}: {check}")
                labels.add(check["name"])
                if check["status"] == "done":
                    path, sep, symbol = check.get("evidence", "").partition("#")
                    target = (ROOT / path).resolve()
                    if not sep or not symbol or not target.is_relative_to(ROOT) or not target.is_file():
                        raise ValueError(f"Missing evidence: {check['name']}")
                    if symbol not in target.read_text(encoding="utf-8"):
                        raise ValueError(f"Evidence changed: {check['evidence']}")
    return groups


def percent(items):
    return graphics.percent(items)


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
                path, symbol = check["evidence"].split("#", 1)
                url = REPO + "/blob/main/" + path + "#:~:text=" + symbol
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
<title>Gana - Engine progress</title><link rel="stylesheet" href="progress.css"><script src="progress.js" defer></script></head>
<body><main>
<header><a class="brand" href="{REPO}">gana <span>/ engine status</span></a><a class="repo" href="{REPO}">GitHub</a></header>
<section class="overview"><h1>Engine progress</h1>
<div class="total"><strong>{total:g}%</strong><span>{done} / {len(items)} verified checks</span></div>
<div class="bar" role="progressbar" aria-label="Checklist progress" aria-valuenow="{total:g}" aria-valuemin="0" aria-valuemax="100"><i style="width:{total}%"></i></div>
<div class="stats"><span><i class="dot done"></i>{done} verified</span><span><i class="dot todo"></i>{len(items)-done} open</span>
<span>{len(groups)} systems</span></div></section>
<section><div class="section-head"><h2>System map</h2><a class="data-link" href="progress.json">Raw data</a></div>
<p class="hint">Each tile is one tracked check. Hover for its name or select it to see the check and evidence.</p>
<div class="map">{graphics.feature_map(groups)}</div></section>
<section><div class="section-head"><h2>Check details</h2></div>
<div class="filters"><label>Search <input id="search" type="search" placeholder="Find a system or check"></label>
<label>Status <select id="status"><option value="all">All statuses</option><option value="done">Verified</option>
<option value="todo">Open</option></select></label></div>
<p id="empty" hidden>No matching checks.</p><div class="cards">{"".join(cards)}</div></section>
<footer>Progress is the number of verified checks divided by all checks in the current
<a href="{REPO}/blob/main/docs/progress.json">catalog</a>. Open checks include unfinished work.
The catalog can grow as the engine develops. Evidence links identify the reviewed source or test.
A green tile does not guarantee the whole system is complete.</footer>
</main></body></html>
'''


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    groups = load_groups()
    page = render(groups)
    outputs = {
        SITE / "index.html": page,
        SITE / "progress.html": page,
        SITE / "progress.json": SOURCE.read_text(encoding="utf-8"),
        ROOT / "docs/status-badges.svg": graphics.badges(groups),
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
