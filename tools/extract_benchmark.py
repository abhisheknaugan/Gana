"""Extract one GANA_BENCH record from a captured benchmark log."""
import argparse
import json
import sys
from pathlib import Path

from compare_benchmarks import parse_metrics, workload_signature
from strict_json import unique_keys


def extract(text):
    records = [line.removeprefix("GANA_BENCH ") for line in text.splitlines()
               if line.startswith("GANA_BENCH ")]
    if len(records) != 1:
        raise ValueError("Expected exactly one benchmark record")
    data = json.loads(records[0], object_pairs_hook=unique_keys)
    if not isinstance(data, dict) or not isinstance(data.get("workload"), dict) or not data["workload"]:
        raise ValueError("Invalid benchmark workload")
    workload_signature(data["workload"])
    parse_metrics(data)
    if "machine" in data and (not isinstance(data["machine"], str)
                              or not data["machine"].strip()
                              or data["machine"] != data["machine"].strip()):
        raise ValueError("Invalid benchmark machine label")
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", help="Captured log path or - for standard input")
    parser.add_argument("output", type=Path)
    parser.add_argument("--machine", help="Explicit machine label for this run")
    parser.add_argument("--overwrite", action="store_true", help="Replace an existing output")
    args = parser.parse_args()
    try:
        if args.log != "-":
            log = Path(args.log)
            if log.resolve() == args.output.resolve() or (
                    log.exists() and args.output.exists() and log.samefile(args.output)):
                raise ValueError("Output must not overwrite the input log")
        text = sys.stdin.read() if args.log == "-" else Path(args.log).read_text(encoding="utf-8-sig")
        data = extract(text)
        if args.machine is not None:
            if not args.machine.strip() or args.machine != args.machine.strip():
                raise ValueError("Invalid machine label")
            if "machine" in data and data["machine"] != args.machine:
                raise ValueError("Machine label differs from log")
            data["machine"] = args.machine
        with args.output.open("w" if args.overwrite else "x", encoding="utf-8") as output:
            output.write(json.dumps(data, indent=2) + "\n")
    except (OSError, ValueError, TypeError) as error:
        parser.exit(2, f"Error: {error}\n")


if __name__ == "__main__":
    main()
