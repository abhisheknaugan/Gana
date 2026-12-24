"""Create a standalone Rust project using a local Gana checkout."""
import argparse
import json
from pathlib import Path
import re

RUST_KEYWORDS = set("""
as async await break const continue crate dyn else enum extern false fn for if impl in
let loop match mod move mut pub ref return self Self static struct super trait true
type unsafe use where while abstract become box do final gen macro override priv
try typeof unsized virtual yield
""".split())


def valid_package_name(name):
    return (isinstance(name, str) and re.fullmatch(r"[a-z][a-z0-9_]{0,63}", name) is not None
            and name not in RUST_KEYWORDS
            and re.fullmatch(r"(?:con|prn|aux|nul|com[1-9]|lpt[1-9])", name) is None)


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
    "localized_ui": """use gana_core::Scene;
use gana_runtime::{
    locale_id, ExecLink, ExecPort, Graph, GraphNode, LocalizationCatalog, NodeKind,
    PlaySession, PluralForm, UiContent, UiDocument, UiInput, UiNode,
};

fn main() -> Result<(), String> {
    let mut catalog = LocalizationCatalog::new("en")?;
    catalog.insert("en", "language", PluralForm::Other, "Switch language".into())?;
    catalog.insert("fr", "language", PluralForm::Other, "Changer de langue".into())?;

    let mut button = UiNode::panel(2, Some(1));
    button.content = UiContent::Button("Switch language".into());
    button.localization_key = Some("language".into());
    let ui = UiDocument { nodes: vec![UiNode::panel(1, None), button] };
    let graph = Graph {
        nodes: vec![
            GraphNode { id: 1, kind: NodeKind::UiClick(2) },
            GraphNode { id: 2, kind: NodeKind::SetLocale(locale_id("fr")?) },
        ],
        exec: vec![ExecLink { from: 1, port: ExecPort::Next, to: 2 }],
        data: vec![],
    };
    let scene = Scene {
        localization_catalog: Some(catalog.encode()?),
        visual_ui: Some(ui.encode()?),
        visual_graph: Some(graph.encode()?),
        ..Default::default()
    };
    let mut play = PlaySession::new(&scene, [0.; 3])?;
    play.ui_mut().ok_or("Missing UI")?.layout(800., 600.)?;
    play.ui_input(UiInput::FocusNext);
    play.ui_input(UiInput::Activate);
    play.advance(1. / 60.)?;
    println!("Active locale: {}", play.locale().ok_or("Missing locale")?);
    println!("Button: {}", play.translate("language", None)?);
    Ok(())
}
""",
}


TEMPLATE_DESCRIPTIONS = {
    "simulation": "Advance a fixed simulation clock and print the number of steps.",
    "scene": "Create an empty scene and report its object count.",
    "localized_ui": "Run a UI button through a visual graph to switch the active locale.",
}


def project_files(name: str, engine: Path, template: str) -> dict[str, str]:
    """Render project files without modifying the destination."""
    if not valid_package_name(name):
        raise ValueError("Use a lowercase Rust package name without keywords or Windows device names")
    if template not in TEMPLATES:
        raise ValueError("Unknown project template")
    engine = engine.resolve()
    for crate in ("gana_core", "gana_runtime"):
        if not (engine / "crates" / crate / "Cargo.toml").is_file():
            raise ValueError("Engine path must point to a Gana checkout")
    core = json.dumps((engine / "crates" / "gana_core").as_posix(), ensure_ascii=False)
    runtime = json.dumps((engine / "crates" / "gana_runtime").as_posix(), ensure_ascii=False)
    return {
        "Cargo.toml": (
            f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2021"\n\n'
            f'[dependencies]\ngana_core = {{ path = {core} }}\n'
            f'gana_runtime = {{ path = {runtime} }}\n\n[workspace]\n'
        ),
        "src/main.rs": TEMPLATES[template],
        "README.md": (
            f"# {name}\n\nTemplate: {template}\n\n"
            f"{TEMPLATE_DESCRIPTIONS[template]}\n\nRun cargo run from this directory.\n\n"
            "The Cargo dependencies point to the local Gana checkout. Update those paths if it moves.\n"
        ),
    }


def create_project(destination: Path, name: str, engine: Path, template: str) -> None:
    files = project_files(name, engine, template)
    destination.mkdir(parents=False, exist_ok=False)
    created = []
    directories = []
    try:
        source = destination / "src"
        source.mkdir()
        directories.append(source)
        for relative, content in files.items():
            path = destination / relative
            with path.open("x", encoding="utf-8") as stream:
                created.append(path)
                stream.write(content)
    except Exception:
        for path in reversed(created):
            path.unlink(missing_ok=True)
        for directory in reversed(directories):
            directory.rmdir()
        destination.rmdir()
        raise


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path, nargs="?")
    parser.add_argument("--name")
    parser.add_argument("--engine", type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument("--template", choices=TEMPLATES, default="simulation")
    parser.add_argument("--list-templates", action="store_true")
    parser.add_argument("--describe-template", choices=TEMPLATES)
    parser.add_argument("--dry-run", action="store_true", help="Show files without writing them")
    args = parser.parse_args()
    if args.describe_template:
        print(TEMPLATE_DESCRIPTIONS[args.describe_template])
        return
    if args.list_templates:
        print("\n".join(TEMPLATES))
        return
    if args.destination is None or args.name is None:
        parser.error("destination and --name are required")
    try:
        if args.dry_run:
            files = project_files(args.name, args.engine, args.template)
            if args.destination.exists():
                raise FileExistsError(f"Destination already exists: {args.destination}")
            print(json.dumps({"destination": str(args.destination), "template": args.template,
                              "files": {name: len(content.encode("utf-8")) for name, content in files.items()}},
                             indent=2))
            return
        create_project(args.destination, args.name, args.engine, args.template)
    except (ValueError, OSError) as error:
        parser.exit(1, f"{error}\n")
    print(args.destination)


if __name__ == "__main__":
    main()
