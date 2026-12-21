"""Compare GANA_PROFILE records captured from the Windows viewport profiler."""
import argparse
import json
import math
from pathlib import Path


def read_profile(text):
    records = {}
    for line in text.splitlines():
        if not line.startswith("GANA_PROFILE "):
            continue
        record = json.loads(line.removeprefix("GANA_PROFILE "))
        if record.get("version") != 1 or not isinstance(record.get("view"), str):
            raise ValueError("Unsupported profile record")
        view = record["view"]
        if view in records:
            raise ValueError(f"Duplicate view: {view}")
        for key in ("cpu_p50_ms", "cpu_p95_ms", "frame_p50_ms", "frame_p95_ms"):
            value = record.get(key)
            if not isinstance(value, (float, int)) or not math.isfinite(value) or value < 0:
                raise ValueError(f"Invalid {key} in {view}")
        gpu = record.get("gpu")
        if gpu is not None:
            for key in ("world_p50_ms", "world_p95_ms", "post_p50_ms", "post_p95_ms"):
                value = gpu.get(key)
                if not isinstance(value, (float, int)) or not math.isfinite(value) or value < 0:
                    raise ValueError(f"Invalid GPU {key} in {view}")
        records[view] = record
    if not records:
        raise ValueError("No profile records found")
    return records


def compare(before, after):
    if before.keys() != after.keys():
        raise ValueError("Profile views differ")
    rows = []
    for view in sorted(before):
        a, b = before[view], after[view]
        for key in ("version", "scene", "width", "height", "device"):
            if key not in a or a[key] != b.get(key):
                raise ValueError(f"Incompatible {key} for {view}")
        for key in ("cpu_p50_ms", "cpu_p95_ms", "frame_p50_ms", "frame_p95_ms"):
            rows.append((view, key, a[key], b[key]))
        if a.get("gpu") is not None and b.get("gpu") is not None:
            for key in ("world_p50_ms", "world_p95_ms", "post_p50_ms", "post_p95_ms"):
                rows.append((view, "gpu_" + key, a["gpu"][key], b["gpu"][key]))
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--max-regression-percent", type=float,
                        help="Fail if synchronized frame p50 rises more than this percentage")
    args = parser.parse_args()
    if args.max_regression_percent is not None and args.max_regression_percent < 0:
        parser.error("Threshold must be nonnegative")
    try:
        rows = compare(read_profile(args.baseline.read_text(encoding="utf-8-sig")),
                       read_profile(args.candidate.read_text(encoding="utf-8-sig")))
    except (OSError, ValueError, TypeError, AttributeError) as error:
        parser.error(str(error))
    failed = False
    for view, metric, old, new in rows:
        delta = (new - old) / old * 100 if old else None
        change = f"{delta:+.1f}%" if delta is not None else "n/a"
        print(f"{view} {metric}: {old:.3f} -> {new:.3f} ms ({change})")
        if (metric == "frame_p50_ms" and args.max_regression_percent is not None
                and ((delta is None and new > 0) or
                     (delta is not None and delta > args.max_regression_percent))):
            failed = True
    return int(failed)


if __name__ == "__main__":
    raise SystemExit(main())
