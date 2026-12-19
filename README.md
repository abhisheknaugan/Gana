# Gana

Gana is an open-source game engine being built in Rust. The aim is to make realistic open-world games easier to create, with a spacious editor and visual scripting for game logic.

The project is at its first development stage. The repository currently contains a Rust workspace and basic scene data. The graphical editor, renderer and visual scripting system are planned and are not available yet.

## Getting started

Install the stable Rust toolchain using [rustup](https://rustup.rs/), then run these commands from the repository folder.

```sh
cargo test --workspace
cargo run -p gana_editor
```

The editor command currently prints a startup message in the terminal. A 3D window is part of the next milestone.

Windows developers also need the Visual Studio C++ build tools and Windows SDK. See [Windows development](docs/windows-setup.md) for setup and build commands.

## Project layout

| Folder | Purpose |
| --- | --- |
| `crates/gana_core` | Shared scene data and engine foundations |
| `crates/gana_editor` | Editor application |
| `docs` | Development plans and design decisions |
| `.github/workflows` | Automated Rust checks |

## Current milestone

The first editor milestone is a 3D viewport with a camera, grid, object selection and transform controls. Scene saving and loading follow as part of the same milestone.

See the [architecture](docs/architecture.md) for system boundaries and the full development sequence. The [roadmap](docs/roadmap.md) tracks planned systems and the [editor design notes](docs/editor-design.md) cover interface guidelines.

The [open-source survey](docs/open-source-survey.md) lists candidate libraries and references, their licenses and integration tradeoffs.

## Contributing

Run `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` before submitting a change. Keep changes focused and update the documentation when behavior changes.

## License

Gana is released under the [MIT license](LICENSE).
