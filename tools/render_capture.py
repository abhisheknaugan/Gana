"""Read RGB PFM HDR captures and P6 PPM display captures for render validation."""
from array import array
from dataclasses import dataclass
import math
from pathlib import Path
import sys

MAX_PIXELS = 8_294_400
MAX_HEADER_LINE = 4096


@dataclass
class Capture:
    width: int
    height: int
    rgb: array


def _line(stream):
    while True:
        line = stream.readline(MAX_HEADER_LINE + 1)
        if not line or len(line) > MAX_HEADER_LINE or not line.endswith(b"\n"):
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
