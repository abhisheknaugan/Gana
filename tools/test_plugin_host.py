"""Run the native plugin example through the host on the current platform."""
import os
from pathlib import Path
import subprocess
import sys


def main() -> None:
    root = Path(__file__).resolve().parents[1]
    subprocess.run(["cargo", "build", "-p", "gana_example_plugin"], cwd=root, check=True)
    target = Path(os.environ.get("CARGO_TARGET_DIR", root / "target"))
    if not target.is_absolute():
        target = root / target
    filename = ("gana_example_plugin.dll" if sys.platform == "win32" else
                "libgana_example_plugin.dylib" if sys.platform == "darwin" else
                "libgana_example_plugin.so")
    command = ["cargo", "run", "-p", "gana_plugins", "--example", "inspect_plugin", "--",
               str(target / "debug" / filename)]
    inspected = subprocess.run(command, cwd=root, check=True, capture_output=True, text=True)
    if "1: Example: say hello" not in inspected.stdout or "Hello from the example plugin" in inspected.stdout:
        raise RuntimeError("Inspection must list commands without invoking them")
    rejected = subprocess.run(command + ["--invoke", "999"], cwd=root, capture_output=True, text=True)
    if rejected.returncode == 0:
        raise RuntimeError("Unknown command was accepted")
    result = subprocess.run(command + ["--invoke", "1"], cwd=root, check=True, capture_output=True, text=True)
    if "Hello from the example plugin" not in result.stdout:
        raise RuntimeError("Plugin did not return its expected log")
    print(result.stdout, end="")


if __name__ == "__main__":
    main()
