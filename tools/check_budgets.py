"""Check repeated benchmark samples against an explicitly selected machine budget."""
import argparse
import json
import math
import statistics
from pathlib import Path

from compare_benchmarks import workload_signature
from strict_json import unique_keys



def read_budget(path):
    data = json.loads(Path(path).read_text(encoding="utf-8-sig"), object_pairs_hook=unique_keys)
    if (not isinstance(data, dict) or not isinstance(data.get("machine"), str)
            or not data["machine"] or not isinstance(data.get("workload"), dict)
            or not data["workload"] or type(data.get("minimum_runs")) is not int
            or data["minimum_runs"] < 1 or not isinstance(data.get("metrics"), dict)
            or not data["metrics"]):
        raise ValueError("Invalid budget profile")
    workload_signature(data["workload"])
    for name, metric in data["metrics"].items():
        if not isinstance(metric, dict):
            raise ValueError(f"Invalid budget metric: {name}")
        limit = metric.get("limit")
        if (isinstance(limit, bool) or not isinstance(limit, (int, float))
                or not math.isfinite(limit) or limit < 0
                or not isinstance(metric.get("unit"), str) or not metric["unit"]
                or metric.get("direction") not in ("lower", "higher")):
            raise ValueError(f"Invalid budget metric: {name}")
    return data


def check_budget(profile, machine, samples):
    if machine != profile["machine"]:
        raise ValueError("Machine label does not match the budget profile")
    paths = [Path(sample).resolve() for sample in samples]
    if len(set(paths)) != len(paths):
        raise ValueError("Duplicate benchmark sample path")
    if len(samples) < profile["minimum_runs"]:
        raise ValueError("Insufficient benchmark runs")
    values = {name: [] for name in profile["metrics"]}
    for sample in samples:
        data = json.loads(Path(sample).read_text(encoding="utf-8-sig"), object_pairs_hook=unique_keys)
        if not isinstance(data, dict):
            raise ValueError(f"Invalid benchmark sample: {sample}")
        if "machine" in data and data["machine"] != machine:
            raise ValueError(f"Machine label differs: {sample}")
        if "sample_count" in data:
            raise ValueError(f"Expected individual benchmark run: {sample}")
        if workload_signature(data.get("workload")) != workload_signature(profile["workload"]):
            raise ValueError(f"Workload differs: {sample}")
        metrics = data.get("metrics")
        if not isinstance(metrics, dict) or metrics.keys() != values.keys():
            raise ValueError(f"Metric names differ: {sample}")
        for name, spec in profile["metrics"].items():
            metric = metrics[name]
            if not isinstance(metric, dict):
                raise ValueError(f"Invalid metric: {name}")
            value = metric.get("value")
            if (isinstance(value, bool) or not isinstance(value, (int, float))
                    or not math.isfinite(value) or value < 0
                    or (metric.get("unit"), metric.get("direction"))
                    != (spec["unit"], spec["direction"])):
                raise ValueError(f"Invalid metric metadata or value: {name}")
            values[name].append(value)
    rows = []
    for name, spec in sorted(profile["metrics"].items()):
        median = statistics.median(values[name])
        failed = median > spec["limit"] if spec["direction"] == "lower" else median < spec["limit"]
        rows.append((name, median, spec["limit"], spec["unit"], failed))
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("profile")
    parser.add_argument("samples", nargs="+")
    parser.add_argument("--machine", required=True, help="Explicit local machine label")
    args = parser.parse_args()
    try:
        rows = check_budget(read_budget(args.profile), args.machine, args.samples)
    except (OSError, ValueError, TypeError, AttributeError) as error:
        parser.exit(2, f"Error: {error}\n")
    for name, median, limit, unit, failed in rows:
        print(f"{'over budget' if failed else 'ok'} {name}: median {median:g}, limit {limit:g} {unit}")
    return int(any(row[-1] for row in rows))


if __name__ == "__main__":
    raise SystemExit(main())
