"""Build the static Gana progress dashboard from the reviewed feature checklist."""
import argparse
import html
import json
from pathlib import Path
import progress_graphics

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / "docs/progress.json"
SITE = ROOT / "site"
WEIGHTS = {"done": 1, "partial": 0.5, "planned": 0}
LABELS = {"done": "Working", "partial": "Partial", "planned": "Planned"}


def load_groups():
    groups = json.loads(SOURCE.read_text(encoding="utf-8"))
    seen = set()
    if not isinstance(groups, list) or not groups:
        raise ValueError("Expected a nonempty list of groups")
    for group in groups:
        key = group["id"]
        if not key.isalnum() or key in seen:
            raise ValueError(f"Invalid or duplicate group id: {key}")
        seen.add(key)
        reference = (ROOT / group["reference"]).resolve()
        if not reference.is_relative_to(ROOT) or not reference.is_file():
            raise ValueError(f"Missing reference for {key}")
        names = set()
        if not group["features"]:
            raise ValueError(f"Empty group: {key}")
        for feature in group["features"]:
            if feature["status"] not in WEIGHTS or feature["name"] in names:
                raise ValueError(f"Invalid feature in {key}: {feature}")
            names.add(feature["name"])
    return groups


def percent(features):
    return round(100 * sum(WEIGHTS[f["status"]] for f in features) / len(features), 1)


def render(groups):
    esc = html.escape
    features = [f for group in groups for f in group["features"]]
    counts = {status: sum(f["status"] == status for f in features) for status in WEIGHTS}
    overall = percent(features)
    cards = []
    for number, group in enumerate(groups, 1):
        cells, rows = [], []
        for index, feature in enumerate(group["features"]):
            name, status = esc(feature["name"]), feature["status"]
            anchor = f'{group["id"]}-{index}'
            label = LABELS[status]
            cells.append(f'<a class="cell {status}" href="#{anchor}" title="{name} · {label}" aria-label="{name}, {label}"></a>')
            rows.append(f'<li id="{anchor}" data-status="{status}" tabindex="-1"><span class="dot {status}"></span><span>{name}</span><small>{label}</small></li>')
        ref = "https://github.com/abhisheknaugan/Gana/blob/main/" + group["reference"]
        cards.append(f'''<article class="card" data-group="{esc(group["name"])}">
<div class="card-head"><div><span class="number">{number:02}</span><h2>{esc(group["name"])}</h2></div><strong>{percent(group["features"]):g}%</strong></div>
<div class="mosaic" aria-label="Feature status map">{"".join(cells)}</div>
<details><summary>Feature list <span>{len(group["features"])}</span></summary>
<ul>{"".join(rows)}</ul><a class="reference" href="{esc(ref)}">Source reference ↗</a></details></article>''')
    return f'''<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Gana · Engine progress</title><link rel="stylesheet" href="progress.css"><script src="progress.js" defer></script></head>
<body><main>
<header><a class="brand" href="https://github.com/abhisheknaugan/Gana">gana <span>/ engine status</span></a><a class="repo" href="https://github.com/abhisheknaugan/Gana">GitHub ↗</a></header>
<section class="overview"><p class="eyebrow">Development dashboard</p><h1>Engine progress</h1>
<p class="intro">A feature-by-feature view of the Gana roadmap.</p>
<div class="total"><strong>{overall:g}%</strong><span>weighted checklist progress</span></div>
<div class="bar" role="progressbar" aria-label="Overall progress" aria-valuenow="{overall:g}" aria-valuemin="0" aria-valuemax="100"><i style="width:{overall}%"></i></div>
<div class="stats"><span><b>{len(features)}</b> tracked features</span>
<span><i class="dot done"></i><b>{counts["done"]}</b> working</span>
<span><i class="dot partial"></i><b>{counts["partial"]}</b> partial</span>
<span><i class="dot planned"></i><b>{counts["planned"]}</b> planned</span></div></section>
<section><div class="section-head"><div><p class="eyebrow">Roadmap</p><h2 class="section-title">Feature map</h2></div>
<a class="data-link" href="progress.json">Raw data ↗</a></div>
<p class="hint">Each tile is one feature. Select a tile to open its details.</p>
<div class="filters"><label>Search <input id="search" type="search" placeholder="Find a system or feature"></label>
<label>Status <select id="status"><option value="all">All statuses</option><option value="done">Working</option><option value="partial">Partial</option><option value="planned">Planned</option></select></label></div>
<p id="empty" hidden>No matching features.</p><div class="cards">{"".join(cards)}</div></section>
<footer>Progress uses equal feature weights. Working counts as 1, partial as 0.5 and planned as 0. Status is reviewed in the
<a href="https://github.com/abhisheknaugan/Gana/blob/main/docs/progress.json">feature checklist</a>. This measures checklist coverage, not remaining engineering time.</footer>
</main></body></html>
'''


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true", help="Fail if generated files differ")
    args = parser.parse_args()
    groups = load_groups()
    page = render(groups)
    outputs = {
        SITE / "index.html": page,
        SITE / "progress.html": page,
        SITE / "progress.json": SOURCE.read_text(encoding="utf-8"),
        ROOT / "docs/status-badges.svg": progress_graphics.badges(
            groups, percent([f for g in groups for f in g["features"]])
        ),
        ROOT / "docs/status-map.svg": progress_graphics.feature_map(groups, percent),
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
