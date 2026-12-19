"""Static SVG graphics for the repository README."""
import html
import math

COLORS = {"done": "#238636", "partial": "#b58b20", "planned": "#38434d"}


def esc(value):
    return html.escape(str(value), quote=True)


def split(items, x, y, width, height, weight):
    """Partition a rectangle by weight, splitting along its longer side."""
    if len(items) == 1:
        yield items[0], (x, y, width, height)
        return
    total = sum(weight(item) for item in items)
    cumulative = 0
    cut = 1
    best = float("inf")
    for i in range(1, len(items)):
        cumulative += weight(items[i - 1])
        error = abs(total / 2 - cumulative)
        if error < best:
            best, cut = error, i
    fraction = sum(weight(item) for item in items[:cut]) / total
    if width >= height:
        a = (x, y, width * fraction, height)
        b = (x + width * fraction, y, width * (1 - fraction), height)
    else:
        a = (x, y, width, height * fraction)
        b = (x, y + height * fraction, width, height * (1 - fraction))
    yield from split(items[:cut], *a, weight)
    yield from split(items[cut:], *b, weight)


def badges(groups, overall):
    features = [f for group in groups for f in group["features"]]
    counts = {s: sum(f["status"] == s for f in features) for s in COLORS}
    entries = [
        ("progress", f"{overall:g}%", "#238636"),
        ("working", f'{counts["done"]}/{len(features)}', "#238636"),
        ("partial", str(counts["partial"]), "#9e7617"),
        ("systems", str(len(groups)), "#2468b4"),
    ]
    pieces, x = [], 0
    for label, value, color in entries:
        left = 18 + len(label) * 7
        right = 18 + len(value) * 7
        pieces.extend([
            f'<rect x="{x}" width="{left}" height="22" fill="#484f56"/>',
            f'<rect x="{x + left}" width="{right}" height="22" fill="{color}"/>',
            f'<text x="{x + left / 2}" y="15">{esc(label)}</text>',
            f'<text x="{x + left + right / 2}" y="15">{esc(value)}</text>',
        ])
        x += left + right + 4
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{x - 4}" height="22" '
            f'viewBox="0 0 {x - 4} 22" role="img" aria-label="Gana progress {overall:g} percent">'
            '<g font-family="Verdana,DejaVu Sans,sans-serif" font-size="11" fill="#fff" '
            'text-anchor="middle">' + "".join(pieces) + '</g></svg>\n')


def feature_map(groups, percent):
    width, height = 840, 480
    parts = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" '
        f'viewBox="0 0 {width} {height}" role="img" aria-label="Gana feature status map">',
        '<defs><pattern id="grid" width="4" height="4" patternUnits="userSpaceOnUse">'
        '<path d="M4 0H0V4" fill="none" stroke="#0d1117" stroke-opacity=".28" stroke-width=".6"/>'
        '</pattern></defs><rect width="100%" height="100%" fill="#0d1117"/>',
        '<g font-family="Verdana,DejaVu Sans,sans-serif" fill="#fff">',
    ]
    for group, (x, y, w, h) in split(groups, 0, 0, width, height, lambda g: len(g["features"])):
        parts.append(f'<g><title>{esc(group["name"])} · {percent(group["features"]):g}%</title>')
        parts.append(f'<rect x="{x+1:.2f}" y="{y+1:.2f}" width="{w-2:.2f}" height="{h-2:.2f}" fill="#20272e"/>')
        label = f'{group["name"]} · {percent(group["features"]):g}%'
        limit = max(4, math.floor((w - 8) / 6.1))
        if len(label) > limit:
            label = group["name"][:max(3, limit - 1)] + "…"
        parts.append(f'<text x="{x+5:.2f}" y="{y+14:.2f}" font-size="10.5" font-weight="bold">{esc(label)}</text>')
        for feature, (a, b, c, d) in split(group["features"], x+3, y+19, w-6, h-22, lambda _: 1):
            color = COLORS[feature["status"]]
            parts.append(f'<g><title>{esc(feature["name"])} · {esc(feature["status"])}</title>'
                         f'<rect x="{a+.5:.2f}" y="{b+.5:.2f}" width="{c-1:.2f}" height="{d-1:.2f}" fill="{color}"/>'
                         f'<rect x="{a+.5:.2f}" y="{b+.5:.2f}" width="{c-1:.2f}" height="{d-1:.2f}" fill="url(#grid)"/>')
            limit = math.floor((c - 5) / 5.5)
            if limit >= 4 and d >= 14:
                name = feature["name"]
                label = name if len(name) <= limit else name[:limit-1] + "…"
                parts.append(f'<text x="{a+3:.2f}" y="{b+11:.2f}" font-size="8.5">{esc(label)}</text>')
            parts.append('</g>')
        parts.append('</g>')
    return "".join(parts) + '</g></svg>\n'
