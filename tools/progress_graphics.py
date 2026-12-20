"""Generate the progress dashboard graphics from the reviewed check catalog."""
import html
import math

BG = "#0d1117"
COLORS = {"done": "#2ea043", "todo": "#6e7681"}


def checks(group):
    return [(feature["name"], check) for feature in group["features"] for check in feature["checks"]]


def esc(value):
    return html.escape(str(value), quote=True)


def percent(items):
    return round(100 * sum(c["status"] == "done" for _, c in items) / len(items), 1) if items else 0


def sections(groups):
    definitions = (
        ("Core and tools", ("foundation", "editor", "assets", "tools")),
        ("World and rendering", ("rendering", "landscape", "world", "effects")),
        ("Gameplay systems", ("runtime", "scripting", "animation", "navigation")),
        ("Production", ("network", "optimization", "readiness")),
    )
    by_id = {group["id"]: group for group in groups}
    used = set()
    result = []
    for title, ids in definitions:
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



def rectangles(count, x, y, width, height):
    """Divide a tile into complete cells, keeping their proportions close to square."""
    if not count:
        return
    rows = max(1, min(count, round(math.sqrt(count * height / width))))
    index = 0
    for row in range(rows):
        columns = count // rows + (row < count % rows)
        for col in range(columns):
            yield index, x + col * width / columns, y + row * height / rows, width / columns, height / rows
            index += 1


def treemap(weights, x, y, width, height):
    """Pack weighted tiles into the available panel without gaps."""
    if not weights:
        return
    areas = [weight * width * height / sum(weights) for weight in weights]

    def score(row, side):
        area = sum(row)
        return max(side * side * max(row) / (area * area), area * area / (side * side * min(row)))

    index = 0
    while areas:
        row = [areas.pop(0)]
        side = min(width, height)
        while areas and score(row + [areas[0]], side) <= score(row, side):
            row.append(areas.pop(0))
        thickness = sum(row) / side
        offset = 0
        for area in row:
            length = area / thickness
            if width >= height:
                yield index, x, y + offset, thickness, length
            else:
                yield index, x + offset, y, length, thickness
            offset += length
            index += 1
        if width >= height:
            x, width = x + thickness, max(0, width - thickness)
        else:
            y, height = y + thickness, max(0, height - thickness)


def feature_map(groups):
    width, panel, gap, panel_height, heading = 1000, 495, 10, 280, 30
    systems = []
    for group in groups:
        entries = []
        index = 0
        for feature in group["features"]:
            cells = []
            for check in feature["checks"]:
                cells.append((f'{group["id"]}-{index}', feature["name"], check))
                index += 1
            entries.append((feature["name"], cells))
        systems.append((group["name"], [cell for _, cells in entries for cell in cells], entries))
    systems.sort(key=lambda entry: -len(entry[1]))
    large, medium, small = systems[:4], systems[4:8], systems[8:]
    small_tiles = [(name, cells) for _, _, entries in small for name, cells in entries]
    small_tiles.sort(key=lambda entry: entry[0].lower())
    columns, row_height = 12, 28
    small_top = 2 * heading + panel_height + gap
    height = small_top + heading + math.ceil(len(small_tiles) / columns) * row_height
    parts = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" '
        f'viewBox="0 0 {width} {height}" role="group" aria-label="Gana progress">',
        f'<rect width="100%" height="100%" fill="{BG}"/>',
        f'<defs><pattern id="cell-lines" width="4" height="4" patternUnits="userSpaceOnUse">'
        f'<path d="M4 0H0V4" fill="none" stroke="{BG}" stroke-width=".55"/></pattern></defs>'
    ]

    def text(x, y, label, size):
        return (f'<text x="{x:.2f}" y="{y:.2f}" font-family="sans-serif" font-size="{size}" '
                f'fill="#fff" stroke="{BG}" stroke-width="3" stroke-linejoin="round" '
                f'paint-order="stroke" pointer-events="none">{esc(label)}</text>')

    def title(label, tiles, x, y):
        entries = [cell for _, cells in tiles for cell in cells]
        done = sum(check["status"] == "done" for _, _, check in entries)
        rate = round(100 * done / len(entries), 1) if entries else 0
        parts.append(text(x + 4, y + 20, f"{label}: {rate:g}% ({done}/{len(entries)})", 16))

    def tile(name, cells, x, y, w, h):
        parts.append(f'<g><title>{esc(name)}</title>')
        for index, cx, cy, cw, ch in rectangles(len(cells), x + 1, y + 1, w - 2, h - 2):
            anchor, feature, check = cells[index]
            label = f'{feature} / {check["name"]} - {check["status"]}'
            parts.append(f'<a href="#{anchor}"><title>{esc(label)}</title>'
                         f'<rect x="{cx:.2f}" y="{cy:.2f}" width="{cw:.2f}" height="{ch:.2f}" '
                         f'fill="{COLORS[check["status"]]}" stroke="{BG}" stroke-width=".5"/></a>')
        parts.append(f'<rect x="{x:.2f}" y="{y:.2f}" width="{w:.2f}" height="{h:.2f}" '
                     f'fill="url(#cell-lines)" pointer-events="none"/>')
        parts.append(f'<rect x="{x:.2f}" y="{y:.2f}" width="{w:.2f}" height="{h:.2f}" '
                     f'fill="none" stroke="{BG}" stroke-width="2" pointer-events="none"/>')
        limit = max(0, int((w - 10) / 7))
        if h > 22 and (len(name) <= limit or limit >= 3):
            parts.append(text(x + 5, y + 16, name[:limit], 12))
        parts.append('</g>')

    title("Gana checklist", [(name, cells) for name, cells, _ in systems], 0, 0)
    for column, (label, subset) in enumerate((("Large systems", large), ("Medium systems", medium))):
        left = column * (panel + gap)
        tiles = [(name, cells) for name, cells, _ in subset]
        title(label, tiles, left, heading)
        for i, x, y, w, h in treemap([len(cells) for _, cells in tiles], left, 2 * heading, panel, panel_height):
            tile(*tiles[i], x, y, w, h)
    title("Small systems", small_tiles, 0, small_top)
    for i, (name, cells) in enumerate(small_tiles):
        tile(name, cells, (i % columns) * width / columns, small_top + heading + (i // columns) * row_height,
             width / columns, row_height)
    return "".join(parts) + '</svg>\n'
