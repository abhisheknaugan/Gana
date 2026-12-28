# Scene size inspection

To inspect a saved scene's serialized byte usage without loading it into the
engine, run

```powershell
python tools/inspect_scene_bytes.py scene.gana-scene --top 10
```

The report counts bytes in the input file, including line endings. It separates
mesh records, terrain records, terrain mesh references, object records and other
data. The largest meshes include material, texture, vertex and triangle byte
counts. The legacy threshold flag identifies files above the former 32 MiB limit.
The scene codec no longer enforces that aggregate limit.

The scanner reads long records in bounded chunks and never changes the input.
It recognizes scene headers through version 67 and reports record sizes without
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
The engine inspection command includes the manifest and referenced mesh and
terrain documents, excluding retained revisions. It loads the scene into memory.
The byte scanner counts only the file passed to it, including reference records.

## Scene bundles with external meshes

Use **File > Save scene as bundle** to create a new folder containing the
scene manifest and separate, revisioned mesh and terrain documents. Use
**File > Open scene bundle** to reopen the folder. Saving an open bundle updates
its manifest after writing the new documents. Older revisions remain available
to existing readers. The destination of a new bundle must not already exist.

Bundle manifests use scene version 61. Legacy single-file scenes and older
terrain bundles remain readable. Mesh documents use lossless zlib compression
when it reduces size, with a 256 MiB decoded document safety bound. Existing
uncompressed mesh documents remain readable. Budgeted bundle loads stage mesh
and terrain documents in separate steps. Budgets count serialized bytes, and
each document is decoded as a unit. The assembled scene retains its meshes in memory.
The single-file save path has no fixed aggregate byte limit. Measure memory and load time
with representative assets before treating bundles as a complete streaming
solution.
