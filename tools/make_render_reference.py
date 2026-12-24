"""Convert a linear RGB PFM capture to an sRGB P6 reference."""
import argparse
from pathlib import Path

from render_capture import paths_alias, read_pfm, write_reference


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--exposure", type=float, default=0.0)
    parser.add_argument("--overwrite", action="store_true", help="Replace an existing reference")
    args = parser.parse_args()
    try:
        if paths_alias(args.input, args.output):
            raise ValueError("Output must not overwrite the input")
        image = read_pfm(args.input)
        write_reference(args.output, image, args.exposure, args.overwrite)
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
