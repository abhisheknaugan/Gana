"""Create a standalone Rust project using a local Gana checkout."""
import argparse
import json
from pathlib import Path
import re

TEMPLATES = {
    "simulation": """use gana_runtime::FixedClock;

fn main() -> Result<(), String> {
    let mut clock = FixedClock::new(60., 4)?;
    let plan = clock.advance(1. / 30.)?;
    println!("Simulation steps: {}", plan.steps);
    Ok(())
}
""",
    "scene": """use gana_core::Scene;

fn main() {
    let scene = Scene::default();
    println!("Scene objects: {}", scene.objects.len());
}
""",
}


def create_project(destination: Path, name: str, engine: Path, template: str) -> None:
    if not re.fullmatch(r"[a-z][a-z0-9_]{0,63}", name):
        raise ValueError("Use a lowercase Rust package name")
    if template not in TEMPLATES:
        raise ValueError("Unknown project template")
    engine = engine.resolve()
    for crate in ("gana_core", "gana_runtime"):
        if not (engine / "crates" / crate / "Cargo.toml").is_file():
            raise ValueError("Engine path must point to a Gana checkout")
    destination.mkdir(parents=False, exist_ok=False)
    (destination / "src").mkdir()
    core = json.dumps((engine / "crates" / "gana_core").as_posix())
    runtime = json.dumps((engine / "crates" / "gana_runtime").as_posix())
    (destination / "Cargo.toml").write_text(
        f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2021"\n\n'
        f'[dependencies]\ngana_core = {{ path = {core} }}\n'
        f'gana_runtime = {{ path = {runtime} }}\n\n[workspace]\n', encoding="utf-8")
    (destination / "src" / "main.rs").write_text(TEMPLATES[template], encoding="utf-8")
    (destination / "README.md").write_text(
        f"# {name}\n\nRun `cargo run` from this directory.\n\n"
        "The Cargo dependencies point to the local Gana checkout. Update those paths if it moves.\n",
        encoding="utf-8")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--name", required=True)
    parser.add_argument("--engine", type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument("--template", choices=TEMPLATES, default="simulation")
    args = parser.parse_args()
    try:
        create_project(args.destination, args.name, args.engine, args.template)
    except (ValueError, OSError) as error:
        parser.exit(1, f"{error}\n")
    print(args.destination)


if __name__ == "__main__":
    main()
