"""Inspect binary PGM heightmaps and estimate Gana terrain bundle budgets."""
import argparse
from array import array
import hashlib
import json
import math
from pathlib import Path
import sys

from terrain_bundle_audit import read_regular
from terrain_bundle_seams import f32

MAX_SIDE = 4097
MAX_BYTES = MAX_SIDE * MAX_SIDE * 2 + 4097


def decode_pgm(data):
    pos = 0
    tokens = []
    spacing = 1.0
    height_range = (0.0, 100.0)
    whitespace = b" \t\r\n\v\f"
    while len(tokens) < 4:
        while pos < len(data) and data[pos] in whitespace and pos <= 4096:
            pos += 1
        if pos >= len(data) or pos > 4096:
            raise ValueError("Invalid or oversized PGM header")
        if data[pos] == ord("#"):
            end = data.find(b"\n", pos, 4097)
            if end < 0:
                raise ValueError("Invalid PGM comment")
            parts = data[pos + 1:end].decode("utf-8").split()
            try:
                if parts and parts[0] == "gana-spacing":
                    spacing = float(parts[1])
                elif parts and parts[0] == "gana-height-range":
                    height_range = (float(parts[1]), float(parts[2]))
            except (IndexError, ValueError) as error:
                raise ValueError("Invalid Gana PGM metadata") from error
            pos = end + 1
            continue
        start = pos
        while pos < len(data) and data[pos] not in whitespace and data[pos] != ord("#") and pos <= 4096:
            pos += 1
        if pos == start or pos > 4096:
            raise ValueError("Invalid PGM token")
        tokens.append(data[start:pos])
    if tokens[0] != b"P5" or pos >= len(data) or data[pos] not in whitespace:
        raise ValueError("Expected binary P5 PGM")
    if data[pos:pos + 2] == b"\r\n":
        pos += 1
    pos += 1
    if any(not token.isdigit() or len(token) > 6 for token in tokens[1:]):
        raise ValueError("Invalid PGM dimensions or maximum")
    width, depth, maximum = map(int, tokens[1:])
    if not (2 <= width <= MAX_SIDE and 2 <= depth <= MAX_SIDE and 1 <= maximum <= 65535):
        raise ValueError("PGM dimensions or maximum out of range")
    spacing = f32(spacing)
    low, high = height_range = tuple(map(f32, height_range))
    if not (math.isfinite(spacing) and f32(0.01) <= spacing < 1000
            and all(math.isfinite(v) and abs(v) <= 10000 for v in (low, high)) and low < high):
        raise ValueError("Invalid PGM spacing or height range")
    stride = 1 if maximum < 256 else 2
    if len(data) - pos != width * depth * stride:
        raise ValueError("PGM pixel length does not match dimensions")
    if stride == 1:
        pixels = data[pos:]
    else:
        pixels = array("H")
        pixels.frombytes(data[pos:])
        if sys.byteorder == "little":
            pixels.byteswap()
    if max(pixels) > maximum:
        raise ValueError("PGM sample exceeds maximum")
    heights = (low + (high - low) * (min(pixels) / maximum),
               low + (high - low) * (max(pixels) / maximum))
    if any(abs(h) > 10000 for h in heights):
        raise ValueError("Height samples exceed Gana bounds")
    return width, depth, maximum, spacing, height_range, pixels, heights


def inspect(data, tile_side):
    if not 2 <= tile_side <= 257:
        raise ValueError("Tile side must be between 2 and 257")
    width, depth, maximum, spacing, height_range, pixels, heights = decode_pgm(data)
    cells = tile_side - 1
    nx, nz = (width - 2) // cells + 1, (depth - 2) // cells + 1
    samples = (width + nx - 1) * (depth + nz - 1)
    scale = (height_range[1] - height_range[0]) / maximum
    max_jump = 0
    for x in range(cells, width - 1, cells):
        for z in range(depth):
            i = z * width + x
            max_jump = max(max_jump, abs(pixels[i] - pixels[i - 1]), abs(pixels[i + 1] - pixels[i]))
    for z in range(cells, depth - 1, cells):
        for x in range(width):
            i = z * width + x
            max_jump = max(max_jump, abs(pixels[i] - pixels[i - width]), abs(pixels[i + width] - pixels[i]))
    return {
        "width": width, "depth": depth, "maximum_sample": maximum,
        "spacing": spacing, "height_range": height_range, "observed_height_range": heights,
        "tile_side": tile_side, "tiles": nx * nz, "bundle_samples": samples,
        "fits_bundle_budget": nx * nz <= 256 and samples <= 4 * 1024 * 1024,
        "max_height_step_at_tile_boundary": max_jump * scale,
        "sha256": hashlib.sha256(data).hexdigest(),
    }


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("heightmap", type=Path)
    parser.add_argument("--tile-side", type=int, default=257)
    parser.add_argument("--require-budget", action="store_true")
    args = parser.parse_args(argv)
    try:
        result = inspect(read_regular(args.heightmap, MAX_BYTES), args.tile_side)
    except (OSError, ValueError, OverflowError) as error:
        print(f"Heightmap inspection failed: {error}", file=sys.stderr)
        return 2
    print(json.dumps(result, indent=2))
    return 1 if args.require_budget and not result["fits_bundle_budget"] else 0


if __name__ == "__main__":
    sys.exit(main())
