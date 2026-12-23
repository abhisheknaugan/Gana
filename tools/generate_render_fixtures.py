"""Generate deterministic offline HDR and reference display captures."""
import argparse
from array import array
from pathlib import Path

from render_capture import Capture, MAX_PIXELS, write_pfm, write_reference


def make_pattern(name, width, height):
    if width <= 0 or height <= 0 or width * height > MAX_PIXELS:
        raise ValueError("Invalid fixture dimensions")
    pixels = array("f")
    for y in range(height):
        for x in range(width):
            u = x / max(1, width - 1)
            v = y / max(1, height - 1)
            if name == "ramp":
                level = 2 ** (-10 + 16 * u)
                rgb = (level, level, level)
            elif name == "colors":
                palette = ((1, 0, 0), (0, 1, 0), (0, 0, 1), (1, 1, 0),
                           (0, 1, 1), (1, 0, 1), (1, 1, 1), (0.18, 0.18, 0.18))
                color = palette[min(7, int(u * 8))]
                level = 2 ** (-4 + 8 * v)
                rgb = tuple(c * level for c in color)
            elif name == "checker":
                level = 4.0 if (x // 8 + y // 8) % 2 else 0.01
                rgb = (level, level * 0.5, level * 0.25)
            else:
                raise ValueError("Unknown fixture pattern")
            pixels.extend(rgb)
    return Capture(width, height, pixels)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, help="New directory for generated files")
    parser.add_argument("--width", type=int, default=256)
    parser.add_argument("--height", type=int, default=128)
    args = parser.parse_args()
    try:
        if args.width <= 0 or args.height <= 0 or args.width * args.height > MAX_PIXELS:
            raise ValueError("Invalid fixture dimensions")
        args.directory.mkdir(parents=True, exist_ok=False)
        for name in ("ramp", "colors", "checker"):
            image = make_pattern(name, args.width, args.height)
            write_pfm(args.directory / (name + ".pfm"), image)
            write_reference(args.directory / (name + ".ppm"), image)
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
