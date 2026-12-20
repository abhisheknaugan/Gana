"""Generate the progress dashboard graphics from the reviewed check catalog."""
import html
import math
import textwrap

BG = "#0d1117"
PANEL = "#161b22"
TILE = "#212832"
COLORS = {"done": "#2ea043", "todo": "#6e7681"}
SECTIONS = (
    ("Core and tools", ("foundation", "editor", "assets", "tools")),
    ("World and rendering", ("rendering", "landscape", "world", "effects")),
    ("Gameplay systems", ("runtime", "scripting", "animation", "navigation")),
    ("Production", ("network", "optimization", "readiness")),
)


def checks(group):
    return [(feature["name"], check) for feature in group["features"] for check in feature["checks"]]


def esc(value):
    return html.escape(str(value), quote=True)


def percent(items):
    return round(100 * sum(c["status"] == "done" for _, c in items) / len(items), 1) if items else 0


def sections(groups):
    """Keep section membership explicit; new systems appear under Production."""
    by_id = {group["id"]: group for group in groups}
    used = set()
    result = []
    for title, ids in SECTIONS:
        members = [by_id[key] for key in ids if key in by_id]
        used.update(key for key in ids if key in by_id)
        result.append((title, members))
    result[-1][1].extend(group for group in groups if group["id"] not in used)
    return [(title, members) for title, members in result if members]


def rate_color(value):
    return "#238636" if value >= 80 else "#9e6a03" if value >= 40 else "#b62324"


def totals(groups):
    items = [item for group in groups for item in checks(group)]
    return sum(check["status"] == "done" for _, check in items), len(items), percent(items)


def badges(groups):
    done, count, rate = totals(groups)
    entries = [("checklist", f"{rate:g}%", rate_color(rate)), ("verified", f"{done}/{count}", "#238636")]
    for title, members in sections(groups):
        _, _, rate = totals(members)
        entries.append((title, f"{rate:g}%", rate_color(rate)))
    pieces, x = [], 0
    for label, value, color in entries:
        left, right = 16 + len(label) * 7, 16 + len(value) * 7
        pieces.extend([
            f'<rect x="{x}" width="{left}" height="22" fill="#484f56"/>',
            f'<rect x="{x + left}" width="{right}" height="22" fill="{color}"/>',
            f'<text x="{x + left / 2}" y="15">{esc(label)}</text>',
            f'<text x="{x + left + right / 2}" y="15">{esc(value)}</text>',
        ])
        x += left + right + 4
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{x-4}" height="22" '
            f'viewBox="0 0 {x-4} 22" role="img" aria-label="Gana checklist progress">'
            '<g font-family="Verdana,DejaVu Sans,sans-serif" font-size="11" fill="#fff" '
            'text-anchor="middle">' + "".join(pieces) + '</g></svg>\n')


def square_grid(count, x, y, side):
    """Place one full square per check, centered in a square area."""
    if not count:
        return
    columns = math.ceil(math.sqrt(count))
    rows = math.ceil(count / columns)
    gap = 2
    size = max(1, (side - gap * (columns - 1)) // columns)
    left = x + (side - (columns * size + gap * (columns - 1))) // 2
    top = y + (side - (rows * size + gap * (rows - 1))) // 2
    for index in range(count):
        yield index, left + (index % columns) * (size + gap), top + (index // columns) * (size + gap), size


def feature_map(groups):
    """Draw square system tiles containing one square per named check."""
    width, panel_width, panel_gap = 1024, 490, 20
    tile_size, tile_gap, inset, header = 150, 8, 12, 42
    columns = 3
    blocks = sections(groups)
    heights = [48 + math.ceil(len(members) / columns) * (tile_size + tile_gap) + 4
               for _, members in blocks]
    positions = []
    y = 12
    for i in range(0, len(blocks), 2):
        positions.append((y, max(heights[i:i+2])))
        y += max(heights[i:i+2]) + panel_gap
    height = y - panel_gap + 12
    parts = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" '
        f'viewBox="0 0 {width} {height}" role="group" aria-label="Gana checklist status map">',
        f'<rect width="100%" height="100%" fill="{BG}"/>',
        '<g font-family="Segoe UI,Arial,sans-serif" fill="#f0f6fc">'
    ]
    offsets = {group["id"]: {id(check): i for i, (_, check) in enumerate(checks(group))}
               for group in groups}
    for n, (title, members) in enumerate(blocks):
        px = 12 + (n % 2) * (panel_width + panel_gap)
        py, ph = positions[n // 2]
        done, count, rate = totals(members)
        parts.append(f'<rect x="{px}" y="{py}" width="{panel_width}" height="{ph}" '
                     f'rx="6" fill="{PANEL}"/>')
        parts.append(f'<text x="{px+inset}" y="{py+20}" font-size="15" font-weight="600">{esc(title)}</text>')
        parts.append(f'<text x="{px+inset}" y="{py+36}" font-size="11" fill="#a6adb3">'
                     f'{done}/{count} verified · {rate:g}%</text>')
        for j, group in enumerate(members):
            x = px + inset + (j % columns) * (tile_size + tile_gap)
            ty = py + 46 + (j // columns) * (tile_size + tile_gap)
            entries = checks(group)
            complete, total, rate = totals([group])
            parts.append(f'<g><title>{esc(group["name"])}: {complete}/{total} verified</title>')
            parts.append(f'<rect x="{x}" y="{ty}" width="{tile_size}" height="{tile_size}" '
                         f'fill="{TILE}" stroke="#30363d"/>')
            lines = textwrap.wrap(group["name"], width=22, break_long_words=True)
            for line, label in enumerate(lines[:2]):
                parts.append(f'<text x="{x+7}" y="{ty+13+line*12}" font-size="11" '
                             f'font-weight="600">{esc(label)}</text>')
            parts.append(f'<rect x="{x+7}" y="{ty+30}" width="6" height="6" fill="{rate_color(rate)}"/>')
            parts.append(f'<text x="{x+17}" y="{ty+36}" font-size="10" fill="#a6adb3">'
                         f'{complete}/{total} · {rate:g}%</text>')
            ordered = entries
            for i, cx, cy, size in square_grid(len(ordered), x+25, ty+header+2, 100):
                feature, check = ordered[i]
                anchor = f'{group["id"]}-{offsets[group["id"]][id(check)]}'
                title_text = f'{group["name"]} / {feature} / {check["name"]} - {check["status"]}'
                parts.append(f'<a href="#{anchor}"><title>{esc(title_text)}</title>'
                             f'<rect x="{cx}" y="{cy}" width="{size}" height="{size}" '
                             f'fill="{COLORS[check["status"]]}"/></a>')
            parts.append('</g>')
    return "".join(parts) + '</g></svg>\n'
