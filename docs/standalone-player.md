# Standalone player

The player runs a scene without starting the editor. On Windows, build the
editor and player together so export can find the sibling executable.

```powershell
cargo build -p gana_editor -p gana_player
cargo run -p gana_editor
```

Use the editor's Export Player action and choose a parent folder. The exporter
creates a new `Gana Game` folder with `bin/gana_player.exe` and
`assets/main.gana-scene`. Optional HLOD and behavior documents sit beside
the scene. Existing game folders are never overwritten.

Run the exported executable directly. Use WASD to move, Space to jump, E to
interact, and hold the right mouse button to look. Click UI controls or use Tab
and Enter to navigate them. Escape closes the player.

For command-line execution, supply a scene explicitly:

```powershell
cargo run -p gana_player -- --scene path/to/main.gana-scene --headless-ticks 120
```

Headless loading and simulation are available on all Rust workspace targets.
Native graphics and audio output currently target Windows. The player presents
runtime terrain, meshes, vegetation, HLOD proxies, particles and scene UI.
The complete editor rendering feature set and native Linux and macOS players
still require release validation.

To exercise the Windows export and GPU path on a machine with OpenGL 3.3 or
newer, build both binaries and run

```powershell
cargo run -p gana_editor -- --player-package-smoke-test
```

The smoke fixture verifies simulation, rendered geometry, UI pixels and button
input. The player also advances a soft particle effect during the test.

## Inspect a streamed world

Export a new world directory with the runtime's `gana_world_export` utility.
The destination must be a new directory. Export a scene with 100-meter cells

```powershell
cargo run -p gana_runtime --bin gana_world_export -- path/to/main.gana-scene path/to/world 100
```

Open the directory or check a route with the standalone player

```powershell
cargo run -p gana_player -- --world path/to/world --observer 0 0
cargo run -p gana_player -- --world path/to/world --world-check --observer 0 0 --observer 600 0
```

The Windows preview uses WASD to fly, Space and Ctrl to move vertically,
Shift to accelerate, and the right mouse button to look. Escape closes it.
The observer coordinates are X and Z in meters. The preview starts at the
authored player start when available, with an optional horizontal override.
The title displays resident cells and estimated memory. Preview coordinates
are limited to the local f32 range.

The headless route check waits for each observer stop, validates the resident
snapshot, and fails on load errors or budget exclusions. It reports each stop's
cell count and peak estimated memory. A stop outside the catalog can legitimately
contain zero cells. The preview is read-only and does not run gameplay, physics,
vegetation simulation or persistence. Export Player still produces a scene package.
Full streamed gameplay and large-world release validation remain open under V1-11
and V1-23.

The Windows rendering fixture can be run on an interactive OpenGL machine

```powershell
cargo test -p gana_player --test world world_preview_gpu_smoke -- --ignored
```

The fixture checks that streamed geometry reaches the framebuffer.
