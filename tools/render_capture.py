"""Read RGB PFM HDR captures and P6 PPM display captures for render validation."""
from array import array
from dataclasses import dataclass
import math
from pathlib import Path
import sys

MAX_PIXELS = 8_294_400
MAX_HEADER_LINE = 4096
MAX_HEADER_BYTES = 64 * 1024


def paths_alias(first, second):
    first, second = Path(first), Path(second)
    return first.resolve() == second.resolve() or (
        first.exists() and second.exists() and first.samefile(second)
    )


@dataclass
class Capture:
    width: int
    height: int
    rgb: array


def _line(stream):
    consumed = 0
    while True:
        line = stream.readline(MAX_HEADER_LINE + 1)
        consumed += len(line)
        if (not line or len(line) > MAX_HEADER_LINE or consumed > MAX_HEADER_BYTES
                or not line.endswith(b"\n")):
            raise ValueError("Invalid or oversized capture header")
        line = line.split(b"#", 1)[0].strip()
        if line:
            return line


def _dimensions(line):
    try:
        width, height = map(int, line.split())
    except (ValueError, TypeError) as error:
        raise ValueError("Invalid capture dimensions") from error
    if width <= 0 or height <= 0 or width * height > MAX_PIXELS:
        raise ValueError("Capture dimensions exceed limits")
    return width, height


def read_pfm(path):
    """Read RGB PFM, applying its scale and converting bottom-up rows to top-down."""
    with Path(path).open("rb") as stream:
        if _line(stream) != b"PF":
            raise ValueError("Expected RGB PFM")
        width, height = _dimensions(_line(stream))
        try:
            scale = float(_line(stream))
        except ValueError as error:
            raise ValueError("Invalid PFM scale") from error
        if not math.isfinite(scale) or scale == 0:
            raise ValueError("Invalid PFM scale")
        size = width * height * 12
        data = stream.read(size + 1)
        if len(data) != size:
            raise ValueError("PFM payload size mismatch")
    values = array("f")
    values.frombytes(data)
    if (scale < 0) != (sys.byteorder == "little"):
        values.byteswap()
    stride = width * 3
    result = array("f")
    for row in range(height - 1, -1, -1):
        for value in values[row * stride:(row + 1) * stride]:
            scaled = value * abs(scale)
            if not math.isfinite(scaled) or scaled < 0 or scaled > 3.4028234e38:
                raise ValueError("PFM contains invalid HDR values")
            result.append(scaled)
    return Capture(width, height, result)



def write_pfm(path, hdr):
    """Write a bounded RGB capture as little-endian, bottom-up PFM."""
    if hdr.width <= 0 or hdr.height <= 0 or hdr.width * hdr.height > MAX_PIXELS:
        raise ValueError("Invalid capture dimensions")
    if len(hdr.rgb) != hdr.width * hdr.height * 3:
        raise ValueError("Invalid capture buffer size")
    if not all(math.isfinite(v) and 0 <= v <= 3.4028234e38 for v in hdr.rgb):
        raise ValueError("HDR color must be finite, nonnegative and representable as float32")
    stride = hdr.width * 3
    with Path(path).open("wb") as stream:
        stream.write(f"PF\n{hdr.width} {hdr.height}\n-1\n".encode("ascii"))
        for row in range(hdr.height - 1, -1, -1):
            values = array("f", hdr.rgb[row * stride:(row + 1) * stride])
            if sys.byteorder != "little":
                values.byteswap()
            stream.write(values.tobytes())


def read_ppm(path):
    """Read a binary P6, 8-bit RGB capture without skipping pixel bytes."""
    with Path(path).open("rb") as stream:
        if _line(stream) != b"P6":
            raise ValueError("Expected binary RGB PPM")
        width, height = _dimensions(_line(stream))
        if _line(stream) != b"255":
            raise ValueError("PPM must have 8-bit channels")
        size = width * height * 3
        data = stream.read(size + 1)
        if len(data) != size:
            raise ValueError("PPM payload size mismatch")
    return Capture(width, height, array("f", (v / 255 for v in data)))


def tone_map_srgb(rgb, exposure=0.0):
    """Match the runtime's peak-preserving highlight compression and sRGB encoding."""
    if not math.isfinite(exposure) or not -8 <= exposure <= 8:
        raise ValueError("Exposure must be between -8 and 8 EV")
    if len(rgb) != 3 or not all(math.isfinite(v) and v >= 0 for v in rgb):
        raise ValueError("HDR color must be finite and nonnegative")
    values = [v * 2 ** exposure for v in rgb]
    if not all(math.isfinite(v) for v in values):
        raise ValueError("Exposure overflow")
    peak = max(values)
    if peak > 0.8:
        scale = (0.8 + 0.2 * (1 - math.exp(-(peak - 0.8) / 0.2))) / peak
        values = [v * scale for v in values]
    return tuple(12.92 * v if v <= 0.0031308 else 1.055 * v ** (1 / 2.4) - 0.055
                 for v in (min(1.0, max(0.0, v)) for v in values))

def compare_captures(hdr, display, exposure=0.0, region=None):
    """Compare tone-mapped HDR against normalized sRGB display pixels."""
    return _compare_channels(hdr, display, lambda rgb: tone_map_srgb(rgb, exposure), region)


def _compare_channels(hdr, display, transform, region):
    if (hdr.width, hdr.height) != (display.width, display.height):
        raise ValueError("Capture dimensions differ")
    if len(hdr.rgb) != hdr.width * hdr.height * 3 or len(display.rgb) != len(hdr.rgb):
        raise ValueError("Invalid capture buffer size")
    if region is None:
        x, y, width, height = 0, 0, hdr.width, hdr.height
    else:
        if len(region) != 4 or not all(type(v) is int for v in region):
            raise ValueError("Region must contain four integers")
        x, y, width, height = region
    if x < 0 or y < 0 or width <= 0 or height <= 0 or x + width > hdr.width or y + height > hdr.height:
        raise ValueError("Region outside capture")
    total = squared = maximum = 0.0
    indices = ((row * hdr.width + col) * 3
               for row in range(y, y + height) for col in range(x, x + width))
    for i in indices:
        source = hdr.rgb[i:i + 3]
        if not all(math.isfinite(v) and v >= 0 for v in source):
            raise ValueError("Invalid reference channel")
        mapped = transform(source)
        for actual, expected in zip(mapped, display.rgb[i:i + 3]):
            if not math.isfinite(expected) or not 0 <= expected <= 1:
                raise ValueError("Invalid display channel")
            error = abs(actual - expected)
            total += error
            squared += error * error
            maximum = max(maximum, error)
    count = width * height * 3
    if not count:
        raise ValueError("Empty capture")
    return {"mae": total / count, "rmse": math.sqrt(squared / count), "max_error": maximum}


def compare_displays(reference, candidate, region=None):
    """Compare two normalized sRGB captures using the same error metrics."""
    def identity(rgb):
        if any(v > 1 for v in rgb):
            raise ValueError("Invalid reference display channel")
        return rgb
    return _compare_channels(reference, candidate, identity, region)


def write_error_map(path, hdr, display, exposure=0.0, display_reference=False, overwrite=True):
    """Write a P6 image of absolute per-pixel maximum channel error."""
    if display_reference:
        compare_displays(hdr, display)
    else:
        compare_captures(hdr, display, exposure)
    pixels = bytearray()
    for i in range(0, len(hdr.rgb), 3):
        mapped = hdr.rgb[i:i + 3] if display_reference else tone_map_srgb(hdr.rgb[i:i + 3], exposure)
        error = max(abs(a - b) for a, b in zip(mapped, display.rgb[i:i + 3]))
        value = min(255, round(error * 255))
        pixels.extend((value, value, value))
    with Path(path).open("wb" if overwrite else "xb") as stream:
        stream.write(f"P6\n{hdr.width} {hdr.height}\n255\n".encode("ascii"))
        stream.write(pixels)



def write_reference(path, hdr, exposure=0.0, overwrite=True):
    """Write a quantized sRGB P6 reference from a linear HDR capture."""
    if hdr.width <= 0 or hdr.height <= 0 or hdr.width * hdr.height > MAX_PIXELS:
        raise ValueError("Invalid capture dimensions")
    if len(hdr.rgb) != hdr.width * hdr.height * 3:
        raise ValueError("Invalid capture buffer size")
    pixels = bytearray()
    for i in range(0, len(hdr.rgb), 3):
        pixels.extend(round(v * 255) for v in tone_map_srgb(hdr.rgb[i:i + 3], exposure))
    with Path(path).open("wb" if overwrite else "xb") as stream:
        stream.write(f"P6\n{hdr.width} {hdr.height}\n255\n".encode("ascii"))
        stream.write(pixels)


def main(argv=None):
    import argparse
    import json

    parser = argparse.ArgumentParser(description="Compare HDR PFM with sRGB PPM captures")
    parser.add_argument("hdr")
    parser.add_argument("display")
    parser.add_argument("--display-reference", action="store_true", help="Compare two P6 sRGB captures")
    parser.add_argument("--exposure", type=float, default=0.0, help="Exposure in EV")
    parser.add_argument("--region", type=int, nargs=4, metavar=("X", "Y", "W", "H"))
    parser.add_argument("--max-rmse", type=float, help="Fail if normalized sRGB RMSE exceeds this value")
    parser.add_argument("--heatmap", help="Write a grayscale P6 error image")
    parser.add_argument("--overwrite", action="store_true", help="Replace an existing heatmap")
    args = parser.parse_args(argv)
    try:
        if args.max_rmse is not None and (not math.isfinite(args.max_rmse) or not 0 <= args.max_rmse <= 1):
            raise ValueError("RMSE threshold must be between 0 and 1")
        if args.heatmap and any(paths_alias(args.heatmap, path) for path in (args.hdr, args.display)):
            raise ValueError("Heatmap must not overwrite an input")
        if args.display_reference and args.exposure != 0:
            raise ValueError("Exposure does not apply to display comparisons")
        hdr = read_ppm(args.hdr) if args.display_reference else read_pfm(args.hdr)
        display = read_ppm(args.display)
        metrics = (compare_displays(hdr, display, args.region) if args.display_reference
                   else compare_captures(hdr, display, args.exposure, args.region))
        if args.heatmap:
            write_error_map(args.heatmap, hdr, display, args.exposure, args.display_reference, args.overwrite)
    except (OSError, ValueError) as error:
        parser.error(str(error))
    print(json.dumps(metrics, sort_keys=True))
    return int(args.max_rmse is not None and metrics["rmse"] > args.max_rmse)


if __name__ == "__main__":
    sys.exit(main())
