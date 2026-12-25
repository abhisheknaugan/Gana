"""Create a reproducible collection of Gana PGM import fixtures."""
import argparse
import json
from pathlib import Path
import sys

from generate_terrain_fixture import plan, write_fixture

KINDS = ("ridge", "basin", "saddle", "steps")


def corpus_plan(width, depth, tile_side, bits, spacing, height_range, seed):
    entries = []
    for kind in KINDS:
        _, info = plan(width, depth, tile_side, bits, spacing, height_range, seed, kind)
        entries.append({"file": f"{kind}.pgm", **info})
    return entries


def create_corpus(directory, width, depth, tile_side, bits, spacing, height_range, seed):
    entries = corpus_plan(width, depth, tile_side, bits, spacing, height_range, seed)
    directory = Path(directory)
    directory.mkdir()
    # Keep partial output for diagnosis if a write fails. Never remove user files.
    for entry in entries:
        result = write_fixture(directory / entry["file"], width, depth, tile_side, bits,
                               spacing, height_range, seed, entry["kind"])
        entry.update(result)
    manifest = {"format": 1, "fixtures": entries}
    with (directory / "terrain-corpus.json").open("x", encoding="utf-8", newline="\n") as stream:
        json.dump(manifest, stream, indent=2, allow_nan=False)
        stream.write("\n")
    return manifest


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", help="New output directory")
    parser.add_argument("--width", type=int, default=513)
    parser.add_argument("--depth", type=int, default=513)
    parser.add_argument("--tile-side", type=int, default=257)
    parser.add_argument("--bits", type=int, choices=(8, 16), default=16)
    parser.add_argument("--spacing", type=float, default=2)
    parser.add_argument("--height-range", type=float, nargs=2, default=(-20, 120))
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args(argv)
    values = (args.width, args.depth, args.tile_side, args.bits, args.spacing, args.height_range, args.seed)
    try:
        result = ({"format": 1, "fixtures": corpus_plan(*values)} if args.dry_run
                  else create_corpus(args.directory, *values))
    except (OSError, ValueError) as error:
        print(f"Terrain corpus generation failed: {error}", file=sys.stderr)
        return 2
    print(json.dumps(result, indent=2, allow_nan=False))
    return 0


if __name__ == "__main__":
    sys.exit(main())
