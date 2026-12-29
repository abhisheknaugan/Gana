"""Generate independent GeoTIFF decoder fixtures with tifffile and imagecodecs.

Optional development dependencies: numpy, tifffile, imagecodecs.
Run from the repository root. The resulting fixtures are committed for Rust tests.
"""
from pathlib import Path

import numpy as np
import tifffile

root = Path("examples/assets")
tags = [
    (33550, "d", 3, (2.5, 2.5, 0.0), False),
    (33922, "d", 6, (0.0, 0.0, 0.0, 100.0, 200.0, 0.0), False),
    (34735, "H", 16, (1, 1, 0, 3, 1024, 0, 1, 1, 3072, 0, 1, 32604, 3076, 0, 1, 9001), False),
]
y, x = np.mgrid[:16, :16]
for dtype, predictor in [(np.uint16, 2), (np.float32, 3)]:
    values = (y * 16 + x).astype(dtype)
    if predictor == 3:
        values = values * np.float32(0.125) - np.float32(3.25)
    for compression in ["deflate", "lzw"]:
        for order, label in [("<", "le"), (">", "be")]:
            for tiled in [False, True]:
                layout = {"tile": (16, 16)} if tiled else {"rowsperstrip": 4}
                name = f"elevation-{compression}-p{predictor}-{label}-{'tile' if tiled else 'strip'}.tif"
                tifffile.imwrite(
                    root / name, values, byteorder=order, photometric="minisblack",
                    compression=compression, predictor=predictor, extratags=tags, **layout,
                )

# Exercise dictionary growth, code-width transitions and clear codes.
i = np.arange(128 * 128, dtype=np.int64).reshape(128, 128)
values = ((i * 7919 + i * i * 17) % 9000).astype(np.uint16)
tifffile.imwrite(
    root / "elevation-lzw-dictionary.tif", values, byteorder="<",
    photometric="minisblack", compression="lzw", predictor=2,
    extratags=tags, rowsperstrip=128,
)
