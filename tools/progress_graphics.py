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


def release_badge(counts):
    """Render verified release gates independently of the subsystem checklist."""
    total = sum(counts.values())
    verified = counts["verified"]
    rate = 100 * verified / total if total else 0
    label = f"{verified}/{total} verified ({rate:.1f}%)"
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="42" '
            f'viewBox="0 0 1000 42" role="img" aria-label="V1 gates: {label}">'
            '<rect width="1000" height="42" rx="5" fill="#161b22"/>'
            '<g font-family="Arial,sans-serif" font-size="15" fill="#e6edf3">'
            '<text x="12" y="18">V1 release gates</text>'
            f'<text x="988" y="18" text-anchor="end">{label}</text></g>'
            '<rect x="12" y="27" width="976" height="6" rx="3" fill="#30363d"/>'
            f'<rect x="12" y="27" width="{round(976 * rate / 100)}" height="6" '
            'rx="2.5" fill="#2ea043"/></svg>\n')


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




def tile_cells(count):
    """Assign complete square cells to checks in spatial order."""
    if not count:
        return 0, []
    minimum = max(12, math.ceil(math.sqrt(count)))
    # Every check must occupy the same number of complete square cells.
    side = next(n for n in range(minimum, minimum + count)
                if n * n % count == 0)

    def morton(point):
        x, y = point
        return sum(((x >> bit) & 1) << (2 * bit) | ((y >> bit) & 1) << (2 * bit + 1)
                   for bit in range(side.bit_length()))

    points = sorted(((x, y) for y in range(side) for x in range(side)), key=morton)
    owners = [[-1] * side for _ in range(side)]
    for i, (x, y) in enumerate(points):
        owners[y][x] = i * count // len(points)
    return side, owners


def feature_map(groups):
    width, columns, header = 1000, min(5, max(1, len(groups))), 30
    size = width / columns
    height = header + math.ceil(len(groups) / columns) * size
    done, count, rate = totals(groups)
    parts = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height:g}" '
        f'viewBox="0 0 {width} {height:g}" role="group" aria-label="Gana progress">',
        f'<rect width="100%" height="100%" fill="{BG}"/>',
        f'<text x="4" y="20" font-family="sans-serif" font-size="16" fill="#fff">'
        f'Gana checklist: {rate:g}% ({done}/{count})</text>'
    ]
    for group_index, group in enumerate(groups):
        x = (group_index % columns) * size
        y = header + (group_index // columns) * size
        entries = checks(group)
        side, owners = tile_cells(len(entries))
        step = size / side
        paths = [[] for _ in entries]
        for row, values in enumerate(owners):
            start = 0
            while start < side:
                owner = values[start]
                end = start + 1
                while end < side and values[end] == owner:
                    end += 1
                paths[owner].append(f'M{start} {row}h{end-start}v1H{start}z')
                start = end
        verified = sum(check["status"] == "done" for _, check in entries)
        parts.append(f'<g transform="translate({x:g} {y:g})"><title>{esc(group["name"])}'
                     f' - {verified}/{len(entries)} verified, {percent(entries):g}%</title>')
        parts.append(f'<g transform="scale({step:.8f})">')
        for i, ((feature, check), segments) in enumerate(zip(entries, paths)):
            label = f'{feature} / {check["name"]} - {check["status"]}'
            parts.append(f'<a href="#{group["id"]}-{i}"><title>{esc(label)}</title>'
                         f'<path d="{"".join(segments)}" fill="{COLORS[check["status"]]}"/></a>')
        parts.append('</g>')
        parts.append(f'<defs><pattern id="grid-{group_index}" width="{step:.8f}" height="{step:.8f}" '
                     f'patternUnits="userSpaceOnUse"><path d="M{step:.8f} 0H0V{step:.8f}" '
                     f'fill="none" stroke="{BG}" stroke-width=".65"/></pattern></defs>')
        parts.append(f'<rect width="{size:g}" height="{size:g}" fill="url(#grid-{group_index})" '
                     f'pointer-events="none"/>')
        parts.append(f'<rect width="{size:g}" height="{size:g}" fill="none" stroke="{BG}" '
                     f'stroke-width="2" pointer-events="none"/>')
        parts.append(f'<text x="6" y="17" font-family="sans-serif" font-size="12" fill="#fff" '
                     f'stroke="{BG}" stroke-width="3" stroke-linejoin="round" paint-order="stroke" '
                     f'pointer-events="none">{esc(group["name"])}</text></g>')
    return "".join(parts) + '</svg>\n'
