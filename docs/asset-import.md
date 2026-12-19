# Asset import

Click Import in the Scene panel or press Ctrl+I. Choose a glTF or GLB file. The editor adds a static mesh instance and opens the Assets list. Click an asset to place another instance. Use F to focus the selection.

The example at `examples/assets/pyramid.gltf` includes its buffer in the file. Imported meshes are stored once per content ID in the scene file. Instances share that geometry. Saving and reopening a scene does not require the original model files.

## Supported geometry

- glTF 2.0 JSON and GLB 2.0
- Static triangle primitives, with or without indices
- Float32 positions and unsigned 8, 16 or 32-bit indices
- Interleaved position buffers and accessor offsets
- Node matrices and translation, rotation and scale
- Per-primitive base color, roughness and metallic factors
- External buffer files inside the model folder and base64 buffer data URIs

The default glTF scene is flattened into one mesh. Node transforms are baked into its vertices. When no scene is declared, root nodes are used. Meshes without nodes are imported at the origin.

## Current limits

Textures, normals, tangents, UVs, cameras and animation are not imported. Material alpha is stored but transparency is not rendered. Skinned meshes, morph targets, sparse accessors, compressed geometry and required extensions are rejected. Only triangle mode is supported.

The prototype limits each mesh to 200,000 vertices and 300,000 triangles. Scene files are limited to 32 MB. Input files and buffers also have size limits. External buffer paths cannot leave the model folder.

Select an object and open Material in the inspector to edit its color, roughness and metallic factors from 0 to 1. Editing creates an object override for all its material slots. Reset restores the imported materials. Changes support undo and redo.

The viewport uses a lightweight face-shading preview. Roughness and metallic appearance are approximate. A physically based GPU renderer, texture support, an external asset cache and level-of-detail generation are planned.

## Checks

Run `cargo test --workspace` for importer, scene round-trip and mesh picking tests. On Windows, run `cargo run -p gana_editor -- --asset-smoke-test` from the repository root to render the example and close the window automatically.

To measure import time on a representative model, run

```sh
cargo run --release -p gana_assets --example import_bench -- examples/assets/pyramid.gltf 100
```

The sample is only a smoke test. Use production-sized models when comparing import performance.

On the Windows development PC, 100 release imports of the five-vertex example measured 0.098 ms median and 0.340 ms maximum. This includes file reading and conversion. No large-model or GPU performance claim follows from this sample.
