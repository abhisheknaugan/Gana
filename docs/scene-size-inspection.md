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
