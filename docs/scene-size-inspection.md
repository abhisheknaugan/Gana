# Scene size inspection

To inspect a saved scene's serialized byte usage without loading it into the
engine, run

```powershell
python tools/inspect_scene_bytes.py scene.gana-scene --top 10
```

The report counts bytes in the input file, including line endings. It separates
mesh records, terrain records, terrain mesh references, object records and other
data. The largest meshes include material, texture, vertex and triangle byte
counts. Negative headroom means the file exceeds the 32 MiB inline scene limit.

The scanner reads long records in bounded chunks and never changes the input.
It recognizes scene headers through version 54 and reports record sizes without
validating their contents. It cannot inspect unsaved editor state or determine
which assets are referenced. Use the engine's `gana_scene_inspect` command on
loadable scenes for validated asset usage and current-encoding size estimates.

The engine inspector also accepts a scene bundle directory. Use JSON for
automation and an optional inline size budget for a pass/fail check.

```text
cargo run -p gana_runtime --bin gana_scene_inspect -- PATH --json --top 10
cargo run -p gana_runtime --bin gana_scene_inspect -- PATH --json --max-inline-bytes 30000000
```

The budget applies to the current inline encoding even for bundle input.
An encoding error or exceeded budget exits with status 1 after reporting the
result. JSON mesh IDs are decimal strings. `--top` and `--unreferenced-only`
filter the mesh list while totals continue to cover the whole scene.
Input bytes for a bundle include the manifest and referenced terrain documents,
excluding retained revisions. The command loads the scene into memory.
