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
    width, height = 840, 480
    parts = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" '
        f'viewBox="0 0 {width} {height}" role="img" aria-label="Gana check status map">',
        f'<rect width="100%" height="100%" fill="{BG}"/>',
        '<g font-family="Verdana,DejaVu Sans,sans-serif" fill="#fff">'
    ]
    ordered = sorted(groups, key=lambda g: -len(checks(g)))
    for group, (x, y, w, h) in layout([(g, len(checks(g))) for g in ordered], 0, 0, width, height):
        items = checks(group)
        label = f'{group["name"]} {percent(items):g}%'
        limit = max(3, int((w - 8) / 6))
        short = label if len(label) <= limit else label[:limit - 1] + "."
        parts.append(f'<g><title>{esc(label)} ({sum(c["status"] == "done" for _, c in items)}/{len(items)})</title>')
        parts.append(f'<rect x="{x+1:.2f}" y="{y+1:.2f}" width="{max(0,w-2):.2f}" '
                     f'height="{max(0,h-2):.2f}" fill="#20272e"/>')
        header = min(18, h * .28)
        if h >= 20 and w >= 28:
            parts.append(f'<text x="{x+4:.2f}" y="{y+min(13,header-2):.2f}" font-size="10" '
                         f'font-weight="bold">{esc(short)}</text>')
        for i, (a, b, c, d) in grid(len(items), x+2, y+header, w-4, h-header-2):
            feature, check = items[i]
            title = f'{group["name"]} / {feature} / {check["name"]} - {check["status"]}'
            parts.append(f'<a href="#{group["id"]}-{i}"><title>{esc(title)}</title>'
                         f'<rect x="{a+.45:.2f}" y="{b+.45:.2f}" width="{max(0,c-.9):.2f}" '
                         f'height="{max(0,d-.9):.2f}" fill="{COLORS[check["status"]]}"/></a>')
        parts.append('</g>')
    return "".join(parts) + '</g></svg>\n'
