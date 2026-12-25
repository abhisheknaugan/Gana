"""Read-only shared-height inspection for aligned terrain in a v54 bundle."""
from array import array
from dataclasses import dataclass
import math
from pathlib import Path
import struct

from terrain_bundle_audit import (
    MAX_DOCUMENT_BYTES, MAX_MANIFEST_BYTES, audit_bundle, fingerprint,
    inspect_document, read_regular, unsigned,
)
from terrain_bundle_layers import layer_signature


def f32(value):
    try:
        result = struct.unpack(">f", struct.pack(">f", float(value)))[0]
    except (ValueError, OverflowError, struct.error) as error:
        raise ValueError("Invalid floating point value") from error
    if not math.isfinite(result):
        raise ValueError("Nonfinite floating point value")
    return result


def decode_heights(data, entry):
    """Decode only height samples. Other terrain channels are not validated here."""
    fields = data.decode("utf-8").splitlines()[1].split(maxsplit=7)
    count = entry.width * entry.depth
    if fields[5] == "rle":
        if len(fields) < 7:
            raise ValueError("Missing terrain height runs")
        encoded = fields[6]
        if len(encoded) % 16 or len(encoded) > count * 16:
            raise ValueError("Invalid terrain height runs")
        heights = array("f")
        for length, bits in struct.iter_unpack(">II", bytes.fromhex(encoded)):
            if not length or length > count - len(heights):
                raise ValueError("Invalid terrain height run length")
            value = struct.unpack(">f", struct.pack(">I", bits))[0]
            heights.extend(array("f", [value]) * length)
    else:
        encoded = fields[5]
        if len(encoded) != count * 8:
            raise ValueError("Invalid terrain height data length")
        heights = array("f", (v[0] for v in struct.iter_unpack(">f", bytes.fromhex(encoded))))
    if len(heights) != count or any(not math.isfinite(h) or abs(h) > 10000 for h in heights):
        raise ValueError("Invalid terrain height samples")
    return heights


def decode_paint(data, entry):
    """Decode normalized RGBA layer weights, using the unpainted base by default."""
    fields = data.decode("utf-8").splitlines()[1].split()
    index = 7 if fields[5] == "rle" else 6
    count = entry.width * entry.depth
    if index >= len(fields) or fields[index] not in ("paint", "paint-rle"):
        return bytes((255, 0, 0, 0)) * count
    if index + 1 >= len(fields):
        raise ValueError("Missing terrain paint data")
    tag, encoded = fields[index:index + 2]
    if tag == "paint":
        if len(encoded) != count * 8:
            raise ValueError("Invalid terrain paint length")
        weights = bytes.fromhex(encoded)
    else:
        if len(encoded) % 16 or len(encoded) > count * 16:
            raise ValueError("Invalid terrain paint runs")
        out = bytearray()
        for length, value in struct.iter_unpack(">II", bytes.fromhex(encoded)):
            if not length or length > count - len(out) // 4:
                raise ValueError("Invalid terrain paint run length")
            out.extend(value.to_bytes(4, "big") * length)
        weights = bytes(out)
    if len(weights) != count * 4 or any(sum(weights[i:i + 4]) != 255 for i in range(0, len(weights), 4)):
        raise ValueError("Invalid terrain paint weights")
    return weights


def surface_normal(tile, index):
    """Estimate the tile-local normal using the engine's height differences."""
    x, z = index % tile.width, index // tile.width
    left, right = max(0, x - 1), min(tile.width - 1, x + 1)
    down, up = max(0, z - 1), min(tile.depth - 1, z + 1)
    dx = (tile.heights[z * tile.width + right] - tile.heights[z * tile.width + left]) / ((right - left) * tile.spacing)
    dz = (tile.heights[up * tile.width + x] - tile.heights[down * tile.width + x]) / ((up - down) * tile.spacing)
    length = math.hypot(dx, 1, dz)
    return (-dx / length, 1 / length, -dz / length)


def normal_angle(a, b):
    cross = (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])
    return math.degrees(math.atan2(math.hypot(*cross), sum(x * y for x, y in zip(a, b))))


@dataclass
class Tile:
    object_id: int
    mesh: int
    origin: tuple
    width: int
    depth: int
    spacing: float
    heights: array
    paint: bytes | None = None
    grid: tuple = (0, 0)


def inspect_seams(directory, selected=None, audit=None, max_findings=0, include_paint=False,
                  include_normals=False, normal_tolerance=0.01):
    if not 0 <= max_findings <= 1000:
        raise ValueError("Maximum findings must be between 0 and 1000")
    if not math.isfinite(normal_tolerance) or not 0 <= normal_tolerance <= 180:
        raise ValueError("Normal tolerance must be between 0 and 180 degrees")
    directory = Path(directory)
    audit = audit if audit is not None else audit_bundle(directory)
    entries = {entry.mesh: entry for entry in audit.terrains}
    manifest_bytes = read_regular(directory / "scene.gana-scene", MAX_MANIFEST_BYTES)
    if fingerprint(manifest_bytes) != audit.manifest_fingerprint:
        raise ValueError("Scene manifest changed during inspection")
    manifest = manifest_bytes.decode("utf-8")
    requested = None if selected is None else set(selected)
    if selected is not None and len(requested) != len(selected):
        raise ValueError("Duplicate object selection")
    objects = []
    seen = set()
    for line in manifest.splitlines():
        if not line.startswith("object "):
            continue
        fields = line.split()
        if len(fields) < 14:
            raise ValueError("Invalid scene object record")
        object_id, parent, mesh = map(unsigned, fields[1:4])
        if object_id in seen:
            raise ValueError("Duplicate scene object ID")
        seen.add(object_id)
        if mesh not in entries or (requested is not None and object_id not in requested):
            continue
        transform = tuple(map(f32, fields[5:14]))
        if parent or transform[1] != 0 or transform[3:6] != (0, 0, 0) or transform[6:9] != (1, 1, 1):
            raise ValueError("Terrain seams require unparented, unrotated, unit-scale objects at Y=0")
        objects.append((object_id, mesh, transform[0], transform[2]))
    if requested is not None and requested != {o[0] for o in objects}:
        raise ValueError("Selection contains an unknown or non-terrain object")
    if not 1 <= len(objects) <= 256:
        raise ValueError("Select between 1 and 256 terrain objects")
    tiles = []
    samples = {}
    layer_definitions = {}
    for object_id, mesh, x, z in sorted(objects):
        entry = entries[mesh]
        spacing = f32(entry.spacing)
        if mesh not in samples:
            data = read_regular(directory / entry.filename, MAX_DOCUMENT_BYTES)
            inspect_document(data, mesh, entry.fingerprint)
            samples[mesh] = (decode_heights(data, entry), decode_paint(data, entry) if include_paint else None)
            if include_paint:
                layer_definitions[mesh] = layer_signature(data)
        origin = (x - (entry.width - 1) * spacing * 0.5, z - (entry.depth - 1) * spacing * 0.5)
        heights, paint = samples[mesh]
        tiles.append(Tile(object_id, mesh, origin, entry.width, entry.depth, spacing, heights, paint))
    if include_paint:
        first = layer_definitions[tiles[0].mesh]
        for tile in tiles[1:]:
            if layer_definitions[tile.mesh] != first:
                raise ValueError(f"Terrain object {tile.object_id} has different layer maps or tiling")
    spacing = tiles[0].spacing
    minimum = tuple(min(tile.origin[a] for tile in tiles) for a in range(2))
    for tile in tiles:
        if tile.spacing != spacing:
            raise ValueError("Terrain spacing differs")
        grid = tuple((tile.origin[a] - minimum[a]) / spacing for a in range(2))
        if any(v > 1_000_000_000 or abs(v - round(v)) > 0.001 for v in grid):
            raise ValueError("Terrain objects do not align to a common sample grid")
        tile.grid = tuple(round(v) for v in grid)
    neighbors = {tile.object_id: set() for tile in tiles}
    for i, a in enumerate(tiles):
        for b in tiles[i + 1:]:
            a_end = (a.grid[0] + a.width - 1, a.grid[1] + a.depth - 1)
            b_end = (b.grid[0] + b.width - 1, b.grid[1] + b.depth - 1)
            overlap = tuple(min(a_end[k], b_end[k]) - max(a.grid[k], b.grid[k]) for k in range(2))
            if all(v > 0 for v in overlap):
                raise ValueError("Terrain objects overlap in their interiors")
            if (overlap[0] == 0 and overlap[1] > 0) or (overlap[1] == 0 and overlap[0] > 0):
                neighbors[a.object_id].add(b.object_id)
                neighbors[b.object_id].add(a.object_id)
    groups = []
    remaining = set(neighbors)
    while remaining:
        pending = [min(remaining)]
        group = set()
        while pending:
            object_id = pending.pop()
            if object_id in group:
                continue
            group.add(object_id)
            pending.extend(neighbors[object_id] - group)
        remaining -= group
        groups.append(sorted(group))
    span_x = max(t.grid[0] + t.width - 1 for t in tiles) - min(t.grid[0] for t in tiles)
    span_z = max(t.grid[1] + t.depth - 1 for t in tiles) - min(t.grid[1] for t in tiles)
    covered_cells = sum((t.width - 1) * (t.depth - 1) for t in tiles)
    missing_cells = span_x * span_z - covered_cells
    borders = {}
    paint_borders = {}
    normal_borders = {}
    for tile in tiles:
        for z in range(tile.depth):
            xs = range(tile.width) if z in (0, tile.depth - 1) else (0, tile.width - 1)
            for x in xs:
                key = (tile.grid[0] + x, tile.grid[1] + z)
                index = z * tile.width + x
                borders.setdefault(key, []).append((tile.object_id, tile.heights[index]))
                if include_paint:
                    paint_borders.setdefault(key, []).append((tile.object_id, tile.paint[index * 4:index * 4 + 4]))
                if include_normals:
                    normal_borders.setdefault(key, []).append((tile.object_id, surface_normal(tile, index)))
    shared = [values for values in borders.values() if len(values) > 1]
    mismatched = [(key, values) for key, values in borders.items()
                  if len(values) > 1 and min(v[1] for v in values) != max(v[1] for v in values)]
    affected = sorted({obj for _, values in mismatched for obj, _ in values})
    result = {
        "shared_samples": len(shared),
        "mismatched_samples": len(mismatched),
        "max_height_difference": max((max(v[1] for v in values) - min(v[1] for v in values)
                                      for _, values in mismatched), default=0.0),
        "affected_objects": affected,
        "bounding_cells": span_x * span_z,
        "missing_cells": missing_cells,
        "edge_connected_groups": groups,
    }
    if max_findings:
        base = tuple(tiles[0].origin[a] - tiles[0].grid[a] * spacing for a in range(2))
        result["findings"] = [
            {"grid": list(key), "world_xz": [base[a] + key[a] * spacing for a in range(2)],
             "heights": [{"object": obj, "height": height} for obj, height in sorted(values)]}
            for key, values in sorted(mismatched)[:max_findings]
        ]
        result["findings_truncated"] = len(mismatched) > max_findings
    if include_paint:
        paint_mismatches = [(key, values) for key, values in paint_borders.items()
                            if len(values) > 1 and any(v != values[0][1] for _, v in values[1:])]
        result["paint"] = {
            "mismatched_samples": len(paint_mismatches),
            "affected_objects": sorted({obj for _, values in paint_mismatches for obj, _ in values}),
        }
        if max_findings:
            result["paint"]["findings"] = [
                {"grid": list(key), "world_xz": [base[a] + key[a] * spacing for a in range(2)],
                 "weights": [{"object": obj, "layers": list(value)} for obj, value in sorted(values)]}
                for key, values in sorted(paint_mismatches)[:max_findings]
            ]
            result["paint"]["findings_truncated"] = len(paint_mismatches) > max_findings
    if include_normals:
        differences = []
        maximum = 0.0
        for key, values in normal_borders.items():
            if len(values) < 2:
                continue
            angle = max(normal_angle(a[1], b[1]) for i, a in enumerate(values) for b in values[i + 1:])
            maximum = max(maximum, angle)
            if angle > normal_tolerance:
                differences.append((key, values, angle))
        result["normals"] = {
            "tolerance_degrees": normal_tolerance,
            "max_angle_degrees": maximum,
            "mismatched_samples": len(differences),
            "affected_objects": sorted({obj for _, values, _ in differences for obj, _ in values}),
        }
        if max_findings:
            result["normals"]["findings"] = [
                {"grid": list(key), "world_xz": [base[a] + key[a] * spacing for a in range(2)],
                 "angle_degrees": angle}
                for key, _, angle in sorted(differences)[:max_findings]
            ]
            result["normals"]["findings_truncated"] = len(differences) > max_findings
    return result
