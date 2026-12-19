"""Generate status graphics from the same checks shown on the dashboard."""
import html
import math

COLORS = {"done": "#238636", "todo": "#38434d"}
BG = "#0d1117"


def checks(group):
    return [(feature["name"], check) for feature in group["features"] for check in feature["checks"]]


def esc(value):
    return html.escape(str(value), quote=True)


def percent(items):
    return round(100 * sum(c["status"] == "done" for _, c in items) / len(items), 1) if items else 0


def layout(items, x, y, width, height):
    """Lay out weighted rectangles, keeping each new strip close to square."""
    if not items:
        return
    total = sum(weight for _, weight in items)
    areas = [(item, weight * width * height / total) for item, weight in items]

    def score(row, side):
        sizes = [area for _, area in row]
        size = sum(sizes)
        return max(side * side * max(sizes) / (size * size),
                   size * size / (side * side * min(sizes)))

    while areas:
        row = [areas.pop(0)]
        while areas and score(row + [areas[0]], min(width, height)) <= score(row, min(width, height)):
            row.append(areas.pop(0))
        thickness = sum(area for _, area in row) / min(width, height)
        offset = 0
        for item, area in row:
            length = area / thickness
            if width >= height:
                yield item, (x, y + offset, thickness, length)
            else:
                yield item, (x + offset, y, length, thickness)
            offset += length
        if width >= height:
            x, width = x + thickness, max(0, width - thickness)
        else:
            y, height = y + thickness, max(0, height - thickness)


def grid(count, x, y, width, height):
    """One rectangle per check, with no implied extra checks in empty cells."""
    if not count or width <= 0 or height <= 0:
        return
    rows = max(1, min(count, round(math.sqrt(count * height / width))))
    index = 0
    for row in range(rows):
        columns = count // rows + (row < count % rows)
        for column in range(columns):
            yield index, (x + column * width / columns, y + row * height / rows,
                          width / columns, height / rows)
            index += 1


def badges(groups):
    items = [item for group in groups for item in checks(group)]
    done = sum(c["status"] == "done" for _, c in items)
    entries = [("progress", f"{percent(items):g}%", "#238636"),
               ("verified", f"{done}/{len(items)}", "#238636"),
               ("systems", str(len(groups)), "#2468b4")]
    pieces, x = [], 0
    for label, value, color in entries:
        left, right = 18 + len(label) * 7, 18 + len(value) * 7
        pieces.extend([
            f'<rect x="{x}" width="{left}" height="22" fill="#484f56"/>',
            f'<rect x="{x + left}" width="{right}" height="22" fill="{color}"/>',
            f'<text x="{x + left / 2}" y="15">{esc(label)}</text>',
            f'<text x="{x + left + right / 2}" y="15">{esc(value)}</text>',
        ])
        x += left + right + 4
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{x - 4}" height="22" '
            f'viewBox="0 0 {x - 4} 22" role="img" aria-label="Gana checklist progress">'
            '<g font-family="Verdana,DejaVu Sans,sans-serif" font-size="11" fill="#fff" '
            'text-anchor="middle">' + "".join(pieces) + '</g></svg>\n')


def feature_map(groups):
    """Draw feature groups as reference-style panels and individual check cells."""
    width, panel, gap, map_height, header = 1000, 495, 10, 280, 30
    entries = []
    for group in groups:
        offset = 0
        for feature in group["features"]:
            items = []
            for check in feature["checks"]:
                items.append((f'{group["id"]}-{offset}', check))
                offset += 1
            entries.append((group["name"], feature["name"], items))
    tiers = [
        ("Larger feature groups", sorted((e for e in entries if len(e[2]) >= 3), key=lambda e: -len(e[2]))),
        ("Medium feature groups", sorted((e for e in entries if len(e[2]) == 2), key=lambda e: e[1].lower())),
        ("Small feature groups", sorted((e for e in entries if len(e[2]) == 1), key=lambda e: e[1].lower())),
    ]
    columns, row_height = 12, 28
    small_height = math.ceil(len(tiers[2][1]) / columns) * row_height
    height = header + map_height + (header + small_height if small_height else 0)
    parts = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" '
        f'viewBox="0 0 {width} {height}" role="group" aria-label="Gana check status map">',
        f'<rect width="100%" height="100%" fill="{BG}"/>',
        f'<defs><pattern id="check-grid" width="4" height="4" patternUnits="userSpaceOnUse">'
        f'<path d="M4 0H0V4" fill="none" stroke="{BG}" stroke-width=".65"/></pattern></defs>',
        '<g font-family="sans-serif" fill="#fff">'
    ]

    def heading(title, subset, x, y):
        all_checks = [c for _, _, items in subset for _, c in items]
        done = sum(c["status"] == "done" for c in all_checks)
        value = f'{title}: {100 * done / len(all_checks):.1f}% ({done}/{len(all_checks)})' if all_checks else title + ": 0/0"
        parts.append(f'<text x="{x+4}" y="{y+21}" font-size="16">{esc(value)}</text>')

    def tile(entry, x, y, w, h):
        system, name, items = entry
        ordered = sorted(items, key=lambda item: item[1]["status"] != "done")
        done = sum(c["status"] == "done" for _, c in items)
        parts.append(f'<g><title>{esc(system + " / " + name)}: {done}/{len(items)}</title>')
        for i, (a, b, c, d) in grid(len(ordered), x+1, y+1, w-2, h-2):
            anchor, check = ordered[i]
            color = "#2ea043" if check["status"] == "done" else "#6e7681"
            title = f'{system} / {name} / {check["name"]} - {check["status"]}'
            parts.append(f'<a href="#{anchor}"><title>{esc(title)}</title>'
                         f'<rect x="{a:.2f}" y="{b:.2f}" width="{c:.2f}" height="{d:.2f}" '
                         f'fill="{color}" stroke="{BG}" stroke-width=".5"/>'
                         f'<rect x="{a:.2f}" y="{b:.2f}" width="{c:.2f}" height="{d:.2f}" '
                         f'fill="url(#check-grid)"/></a>')
        parts.append(f'<rect x="{x:.2f}" y="{y:.2f}" width="{w:.2f}" height="{h:.2f}" '
                     f'fill="none" stroke="{BG}" stroke-width="2" pointer-events="none"/>')
        limit = int((w-10) / 7)
        label = name if len(name) <= limit else name[:max(0, limit-1)] + "."
        if h > 22 and limit >= 3:
            parts.append(f'<text x="{x+5:.2f}" y="{y+16:.2f}" font-size="12" '
                         f'stroke="{BG}" stroke-width="3" paint-order="stroke" '
                         f'pointer-events="none">{esc(label)}</text>')
        parts.append('</g>')

    for index, (title, subset) in enumerate(tiers[:2]):
        left = index * (panel + gap)
        heading(title, subset, left, 0)
        for entry, (x, y, w, h) in layout([(e, len(e[2])) for e in subset], left, header, panel, map_height):
            tile(entry, x, y, w, h)
    if tiers[2][1]:
        top = header + map_height
        heading(tiers[2][0], tiers[2][1], 0, top)
        for i, entry in enumerate(tiers[2][1]):
            tile(entry, (i % columns) * width / columns, top + header + (i // columns) * row_height,
                 width / columns, row_height)
    return "".join(parts) + '</g></svg>\n'
