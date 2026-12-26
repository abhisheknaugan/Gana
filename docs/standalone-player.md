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
