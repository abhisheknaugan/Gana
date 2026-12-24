"""Compare measured benchmark JSON files. Exit 1 on regression, 2 on invalid input."""
import argparse
import json
import math
from pathlib import Path
from strict_json import unique_keys


def read_metrics(path):
    data = json.loads(Path(path).read_text(encoding="utf-8-sig"), object_pairs_hook=unique_keys)
    return parse_metrics(data)


def parse_metrics(data):
    if not isinstance(data, dict) or not isinstance(data.get("metrics"), dict) or not data["metrics"]:
        raise ValueError("Expected a nonempty metrics object")
    result = {}
    for name, metric in data["metrics"].items():
        if not isinstance(metric, dict):
            raise ValueError(f"Invalid metric: {name}")
        value = metric.get("value")
        unit = metric.get("unit")
        direction = metric.get("direction")
        if (isinstance(value, bool) or not isinstance(value, (int, float))
                or not math.isfinite(value) or value < 0
                or not isinstance(unit, str) or not unit
                or direction not in ("lower", "higher")):
            raise ValueError(f"Invalid metric: {name}")
        result[name] = (value, unit, direction)
    return result


def workload_signature(workload):
    if not isinstance(workload, dict) or not workload:
        raise ValueError("Invalid benchmark workload")
    try:
        return json.dumps(workload, sort_keys=True, separators=(",", ":"), allow_nan=False)
    except (ValueError, TypeError) as error:
        raise ValueError("Invalid benchmark workload") from error


def check_workload(baseline_path, candidate_path):
    def workload(path):
        data = json.loads(Path(path).read_text(encoding="utf-8-sig"), object_pairs_hook=unique_keys)
        if not isinstance(data, dict) or not isinstance(data.get("workload"), dict) or not data["workload"]:
            raise ValueError("Invalid benchmark workload")
        machine = data.get("machine")
        if "machine" in data and (not isinstance(machine, str) or not machine.strip() or machine != machine.strip()):
            raise ValueError("Invalid benchmark machine label")
        return workload_signature(data["workload"]), machine

    old_workload, old_machine = workload(baseline_path)
    new_workload, new_machine = workload(candidate_path)
    if old_workload != new_workload:
        raise ValueError("Benchmark workloads differ")
    if old_machine != new_machine:
        raise ValueError("Benchmark machine labels differ")


def compare(baseline, candidate, relative=0.05, absolute=0.0):
    if not math.isfinite(relative) or not math.isfinite(absolute) or min(relative, absolute) < 0:
        raise ValueError("Tolerances must be finite and nonnegative")
    if baseline.keys() != candidate.keys():
        raise ValueError("Benchmark metric names differ")
    rows = []
    for name in sorted(baseline):
        old, unit, direction = baseline[name]
        new, new_unit, new_direction = candidate[name]
        if (unit, direction) != (new_unit, new_direction):
            raise ValueError(f"Metric metadata differs: {name}")
        delta = new - old if direction == "lower" else old - new
        tolerance = max(absolute, old * relative)
        rows.append((name, old, new, unit, delta > tolerance))
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline")
    parser.add_argument("candidate")
    parser.add_argument("--relative", type=float, default=0.05)
    parser.add_argument("--absolute", type=float, default=0.0)
    parser.add_argument("--json", action="store_true", help="Emit a machine-readable report")
    args = parser.parse_args()
    try:
        check_workload(args.baseline, args.candidate)
        rows = compare(read_metrics(args.baseline), read_metrics(args.candidate),
                       args.relative, args.absolute)
    except (OSError, ValueError, TypeError) as error:
        parser.exit(2, f"Error: {error}\n")
    if args.json:
        report = [{"name": name, "baseline": old, "candidate": new, "unit": unit,
                   "regression": failed} for name, old, new, unit, failed in rows]
        print(json.dumps({"metrics": report, "regression": any(row[-1] for row in rows)}, sort_keys=True))
    else:
        for name, old, new, unit, failed in rows:
            print(f"{'regression' if failed else 'ok'} {name}: {old:g} -> {new:g} {unit}")
    return int(any(row[-1] for row in rows))


if __name__ == "__main__":
    raise SystemExit(main())
