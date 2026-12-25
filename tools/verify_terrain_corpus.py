"""Verify a local terrain fixture corpus without changing its files."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import sys

from generate_terrain_corpus import KINDS, corpus_plan
from generate_terrain_fixture import fixture_chunks, plan
from inspect_terrain_heightmap import MAX_BYTES, decode_pgm
from strict_json import unique_keys
from terrain_bundle_audit import read_regular


def verify_corpus(directory, recompute=False):
    directory = Path(directory)
    raw = read_regular(directory / "terrain-corpus.json", 64 * 1024)
    manifest = json.loads(raw.decode("utf-8"), object_pairs_hook=unique_keys)
    if (not isinstance(manifest, dict) or set(manifest) != {"format", "fixtures"}
            or type(manifest["format"]) is not int or manifest["format"] != 1
            or not isinstance(manifest["fixtures"], list) or len(manifest["fixtures"]) != len(KINDS)):
        raise ValueError("Invalid terrain corpus manifest")
    first = manifest["fixtures"][0]
    if not isinstance(first, dict):
        raise ValueError("Invalid fixture entry")
    keys = ("width", "depth", "tile_side", "bits", "spacing", "height_range", "seed")
    if any(key not in first for key in keys):
        raise ValueError("Missing fixture settings")
    if any(type(first[k]) is not int for k in ("width", "depth", "tile_side", "bits", "seed")):
        raise ValueError("Invalid fixture dimensions or seed")
    if (type(first["spacing"]) not in (int, float) or not isinstance(first["height_range"], list)
            or len(first["height_range"]) != 2
            or any(type(v) not in (int, float) for v in first["height_range"])):
        raise ValueError("Invalid fixture sampling")
    settings = tuple(first[k] for k in keys)
    expected = corpus_plan(*settings)
    expected_names = {"terrain-corpus.json", *(f"{kind}.pgm" for kind in KINDS)}
    if {p.name for p in directory.iterdir()} != expected_names:
        raise ValueError("Corpus has missing or unexpected files")
    results = []
    for entry, spec in zip(manifest["fixtures"], expected):
        if not isinstance(entry, dict) or set(entry) != set(spec) | {"sha256"}:
            raise ValueError("Invalid fixture fields")
        if any(entry[k] != v for k, v in spec.items()):
            raise ValueError("Fixture settings differ from the declared corpus")
        digest = entry["sha256"]
        if not isinstance(digest, str) or not re.fullmatch(r"[0-9a-f]{64}", digest):
            raise ValueError("Invalid fixture SHA-256")
        data = read_regular(directory / spec["file"], MAX_BYTES)
        if len(data) != spec["bytes"] or hashlib.sha256(data).hexdigest() != digest:
            raise ValueError(f"Fixture size or SHA-256 differs: {spec['file']}")
        width, depth, maximum, spacing, height_range, _, _ = decode_pgm(data)
        if ((width, depth, maximum, spacing, list(height_range)) !=
                (spec["width"], spec["depth"], 255 if spec["bits"] == 8 else 65535,
                 spec["spacing"], spec["height_range"])):
            raise ValueError(f"PGM metadata differs: {spec['file']}")
        if recompute:
            header, _ = plan(*settings[:4], settings[4], settings[5], settings[6], spec["kind"])
            generated = hashlib.sha256()
            for chunk in fixture_chunks(header, width, depth, spec["bits"], spec["seed"], spec["kind"]):
                generated.update(chunk)
            if generated.hexdigest() != digest:
                raise ValueError(f"Fixture differs from deterministic generation: {spec['file']}")
        results.append({"file": spec["file"], "sha256": digest, "bytes": len(data)})
    return {"format": 1, "recomputed": recompute, "fixtures": results}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory")
    parser.add_argument("--recompute", action="store_true", help="Regenerate hashes in memory from the seed")
    args = parser.parse_args(argv)
    try:
        result = verify_corpus(args.directory, args.recompute)
    except (OSError, ValueError, TypeError, OverflowError) as error:
        print(f"Terrain corpus verification failed: {error}", file=sys.stderr)
        return 1
    print(json.dumps(result, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
