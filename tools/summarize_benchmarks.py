"""Summarize repeated benchmark samples for one explicitly named machine."""
import argparse
import json
from pathlib import Path
import statistics

from compare_benchmarks import parse_metrics, workload_signature
from strict_json import unique_keys


def summarize(paths, machine):
    if not isinstance(machine, str) or not machine.strip() or machine != machine.strip():
        raise ValueError("A nonempty machine label is required")
    paths = [Path(path).resolve() for path in paths]
    if len(paths) < 2 or len(set(paths)) != len(paths):
        raise ValueError("At least two distinct sample files are required")
    workload = None
    signature = None
    metadata = {}
    values = {}
    for path in paths:
        data = json.loads(path.read_text(encoding="utf-8-sig"), object_pairs_hook=unique_keys)
        if not isinstance(data, dict) or not isinstance(data.get("workload"), dict) or not data["workload"]:
            raise ValueError(f"Invalid workload: {path}")
        if "sample_count" in data:
            raise ValueError(f"Expected individual benchmark run: {path}")
        if "machine" in data and data["machine"] != machine:
            raise ValueError(f"Machine label differs: {path}")
        current_signature = workload_signature(data["workload"])
        if workload is None:
            workload = data["workload"]
            signature = current_signature
        elif signature != current_signature:
            raise ValueError(f"Workload differs: {path}")
        metrics = parse_metrics(data)
        if not metadata:
            metadata = {name: (unit, direction) for name, (_, unit, direction) in metrics.items()}
            values = {name: [] for name in metrics}
        if metrics.keys() != metadata.keys():
            raise ValueError(f"Metric names differ: {path}")
        for name, (value, unit, direction) in metrics.items():
            if (unit, direction) != metadata[name]:
                raise ValueError(f"Metric metadata differs: {name}")
            values[name].append(value)
    result = {"machine": machine, "workload": workload, "sample_count": len(paths),
              "metrics": {}, "distribution": {}}
    for name in sorted(values):
        samples = values[name]
        median = statistics.median(samples)
        unit, direction = metadata[name]
        result["metrics"][name] = {"value": median, "unit": unit, "direction": direction}
        result["distribution"][name] = {
            "min": min(samples), "max": max(samples),
            "median_absolute_deviation": statistics.median(abs(v - median) for v in samples),
        }
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("samples", nargs="+", type=Path)
    parser.add_argument("--machine", required=True)
    args = parser.parse_args()
    try:
        print(json.dumps(summarize(args.samples, args.machine), indent=2, sort_keys=True, allow_nan=False))
    except (OSError, ValueError, TypeError) as error:
        parser.exit(2, f"Error: {error}\n")


if __name__ == "__main__":
    main()
