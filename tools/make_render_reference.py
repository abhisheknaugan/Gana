"""Convert a linear RGB PFM capture to an sRGB P6 reference."""
import argparse
from pathlib import Path

from render_capture import read_pfm, write_reference


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--exposure", type=float, default=0.0)
    args = parser.parse_args()
    try:
        if args.input.resolve() == args.output.resolve():
            raise ValueError("Output must not overwrite the input")
        image = read_pfm(args.input)
        write_reference(args.output, image, args.exposure)
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
