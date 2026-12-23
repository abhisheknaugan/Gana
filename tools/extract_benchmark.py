"""Extract one GANA_BENCH record from a captured benchmark log."""
import argparse
import json
import sys
from pathlib import Path

from compare_benchmarks import parse_metrics, workload_signature


def extract(text):
    records = [line.removeprefix("GANA_BENCH ") for line in text.splitlines()
               if line.startswith("GANA_BENCH ")]
    if len(records) != 1:
        raise ValueError("Expected exactly one benchmark record")
    data = json.loads(records[0])
    if not isinstance(data, dict) or not isinstance(data.get("workload"), dict) or not data["workload"]:
        raise ValueError("Invalid benchmark workload")
    workload_signature(data["workload"])
    parse_metrics(data)
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", help="Captured log path or - for standard input")
    parser.add_argument("output", type=Path)
    parser.add_argument("--machine", help="Explicit machine label for this run")
    args = parser.parse_args()
    try:
        text = sys.stdin.read() if args.log == "-" else Path(args.log).read_text(encoding="utf-8-sig")
        data = extract(text)
        if args.machine is not None:
            if not args.machine.strip() or args.machine != args.machine.strip():
                raise ValueError("Invalid machine label")
            if "machine" in data and data["machine"] != args.machine:
                raise ValueError("Machine label differs from log")
            data["machine"] = args.machine
        args.output.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")
    except (OSError, ValueError, TypeError) as error:
        parser.exit(2, f"Error: {error}\n")


if __name__ == "__main__":
    main()
