"""Generate deterministic binary PGM terrain fixtures for Gana import tests."""
import argparse
import hashlib
import json
import math
from pathlib import Path
import struct
import sys

Q = 65535
MASK = (1 << 32) - 1


def mix32(value):
    value &= MASK
    value = ((value ^ (value >> 16)) * 0x7FEB352D) & MASK
    value = ((value ^ (value >> 15)) * 0x846CA68B) & MASK
    return (value ^ (value >> 16)) & MASK


def lattice(x, z, seed):
    return mix32((x * 0x9E3779B1) ^ (z * 0x85EBCA77) ^ seed) & Q


def smooth(t):
    return t * t * (3 * Q - 2 * t) // (Q * Q)


def lerp(a, b, t):
    return (a * (Q - t) + b * t + Q // 2) // Q


def noise(x, z, scale, seed):
    ix, rx = divmod(x, scale)
    iz, rz = divmod(z, scale)
    tx, tz = smooth(rx * Q // scale), smooth(rz * Q // scale)
    return lerp(lerp(lattice(ix, iz, seed), lattice(ix + 1, iz, seed), tx),
                lerp(lattice(ix, iz + 1, seed), lattice(ix + 1, iz + 1, seed), tx), tz)


def sample(kind, x, z, width, depth, seed):
    if kind == "ridge":
        broad = noise(x, z, 128, seed)
        detail = noise(x, z, 32, seed ^ 0xA511E9B3)
        ridge = Q - abs(2 * noise(x, z, 64, seed ^ 0x63D83595) - Q)
        return (3 * broad + 2 * ridge + detail) // 6
    if kind == "basin":
        dx, dz = (2 * x - width + 1) * Q // (width - 1), (2 * z - depth + 1) * Q // (depth - 1)
        return min(Q, (dx * dx + dz * dz) // Q)
    if kind == "saddle":
        dx, dz = (2 * x - width + 1) * Q // (width - 1), (2 * z - depth + 1) * Q // (depth - 1)
        return max(0, min(Q, Q // 2 + (dx * dx - dz * dz) // (2 * Q)))
    if kind == "steps":
        return ((x // 16 + z // 16) % 8) * Q // 7
    raise ValueError("Unknown terrain fixture kind")


def plan(width, depth, tile_side, bits, spacing, height_range, seed, kind):
    if not (2 <= width <= 4097 and 2 <= depth <= 4097 and 2 <= tile_side <= 257):
        raise ValueError("Invalid dimensions or tile side")
    if bits not in (8, 16) or kind not in ("ridge", "basin", "saddle", "steps"):
        raise ValueError("Invalid bit depth or terrain kind")
    min_spacing = struct.unpack(">f", struct.pack(">f", 0.01))[0]
    if not (math.isfinite(spacing) and min_spacing <= spacing < 1000):
        raise ValueError("Invalid spacing")
    low, high = height_range
    if not (all(math.isfinite(v) and abs(v) <= 10000 for v in (low, high)) and low < high):
        raise ValueError("Invalid height range")
    # Gana reads these values as f32. Reject values that collapse at that precision.
    spacing, low, high = (struct.unpack(">f", struct.pack(">f", v))[0] for v in (spacing, low, high))
    if not (min_spacing <= spacing < 1000 and low < high):
        raise ValueError("Spacing or height range is invalid at f32 precision")
    if not 0 <= seed <= MASK:
        raise ValueError("Seed must fit an unsigned 32-bit integer")
    cells = tile_side - 1
    nx, nz = (width - 2) // cells + 1, (depth - 2) // cells + 1
    tiles = nx * nz
    if tiles > 256:
        raise ValueError("Fixture exceeds the 256 terrain tile limit")
    maximum = 255 if bits == 8 else Q
    header = (f"P5\n#gana-spacing {spacing:.9g}\n#gana-height-range {low:.9g} {high:.9g}\n"
              f"{width} {depth}\n{maximum}\n").encode("ascii")
    bundle_samples = (width + nx - 1) * (depth + nz - 1)
    return header, {"width": width, "depth": depth, "bits": bits, "tile_side": tile_side,
                    "tiles": tiles, "bytes": len(header) + width * depth * (bits // 8),
                    "bundle_samples": bundle_samples, "fits_bundle_budget": bundle_samples <= 4 * 1024 * 1024,
                    "spacing": spacing, "height_range": [low, high],
                    "kind": kind, "seed": seed}


def fixture_chunks(header, width, depth, bits, seed, kind):
    yield header
    for z in range(depth):
        row = (sample(kind, x, z, width, depth, seed) for x in range(width))
        if bits == 16:
            yield b"".join(struct.pack(">H", value) for value in row)
        else:
            yield bytes((value * 255 + Q // 2) // Q for value in row)


def write_fixture(path, width, depth, tile_side, bits, spacing, height_range, seed, kind):
    header, info = plan(width, depth, tile_side, bits, spacing, height_range, seed, kind)
    path = Path(path)
    digest = hashlib.sha256()
    stream = path.open("xb")
    try:
        with stream:
            for data in fixture_chunks(header, width, depth, bits, seed, kind):
                stream.write(data)
                digest.update(data)
        info["sha256"] = digest.hexdigest()
        return info
    except BaseException:
        path.unlink(missing_ok=True)
        raise


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", help="New PGM file")
    parser.add_argument("--width", type=int, default=513)
    parser.add_argument("--depth", type=int, default=513)
    parser.add_argument("--tile-side", type=int, default=257)
    parser.add_argument("--bits", type=int, choices=(8, 16), default=16)
    parser.add_argument("--spacing", type=float, default=2)
    parser.add_argument("--height-range", type=float, nargs=2, default=(-20, 120))
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--kind", choices=("ridge", "basin", "saddle", "steps"), default="ridge")
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args(argv)
    values = (args.width, args.depth, args.tile_side, args.bits, args.spacing, args.height_range, args.seed, args.kind)
    try:
        if args.dry_run:
            _, info = plan(*values)
        else:
            info = write_fixture(args.output, *values)
    except (OSError, ValueError) as error:
        print(f"Terrain fixture generation failed: {error}", file=sys.stderr)
        return 2
    print(json.dumps(info, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
