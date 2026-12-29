# Asset import

## Tiled PNG conversion

Convert a PNG up to 4096 pixels per side and 64 MiB on disk into separate
RGBA8 PNG textures with a `tiles.json` coordinate manifest.

```powershell
cargo run --release -p gana_assets --bin gana_texture_tiles -- SOURCE.png NEW_DIRECTORY 1024
```

The output directory must not exist. Tile sides must be multiples of eight
between 8 and 1024. Edge tiles retain their actual dimensions. The manifest uses
top-left pixel offsets. Sixteen-bit input is converted to RGBA8, as in normal
texture import. The decoder retains the source scan while emitting one tile at a
time. The output tiles can be imported individually. Scene assignment of the
coordinate manifest remains open. Use the virtual texture compiler below for
opt-in atlas sampling.

## Virtual texture pages

Compile a PNG into a checked page pyramid in a new directory.

```powershell
cargo run --release -p gana_assets --bin gana_virtual_texture -- SOURCE.png NEW_DIRECTORY color 256
```

Choose `color`, `data` or `normal` for usage-aware mip filtering. Page sides
must be powers of two from 32 to 1024. Source limits match tiled PNG conversion.
`FileVirtualTexture::open` reads `pages.gvt` and validates the page table.
Individual pages are decoded and checked on demand. Edge pages are padded.

In the editor, select a PNG in the content browser and choose the desired virtual
texture build action in its inspector. Choose a new output folder name in the
save dialog. The background build uses 256 pixel pages and reports the manifest
path when finished. Existing folders are preserved. Scene documents can store
project-relative virtual texture bindings. The asset resolver checks manifest
usage against the channel. To assign a product, open its containing asset folder,
inspect a mesh asset and choose Edit material slot. Select the channel's manifest
inside the asset folder. The opt-in scene renderer supports virtual channels
through atlas bindings. Export Game copies the referenced products into the
game's assets folder. The standalone player streams checked pages and keeps
resident ancestors as fallback. The editor viewport also streams projected
pages through shared GPU atlases. If initialization fails, it reports the error
and can display a background preview mip up to 1024 pixels per side.
Save Scene Bundle copies referenced virtual products into the bundle at their
relative paths. Opening the relocated bundle resolves those products locally.
Updating a bundle verifies existing products and rejects conflicting content
without overwriting it. Ordinary scene files still reference the project folder.

The runtime `VirtualTextureStreamer` accepts this source and returns page
uploads for `GlVirtualPageDevice`. Request pages using `TexturePage` coordinates.
Upload returned pages in order before drawing. If an upload fails, remove its
device slot and invalidate the page in the streamer before retrying. Release
device slots returned by unregister or invalidate. The synchronous streamer reads
on the calling thread. Alternatively, create an `AsyncVirtualTextureStreamer`
with a slot count and read queue capacity. Call `begin_frame`, request pages,
then call `schedule` and `poll` each frame. Upload the returned pages on the
render thread. Check `errors` and use `retry` after correcting a source.
Unregistering discards late results. `shutdown` joins the worker and may wait
for an active read. Dropping the streamer does not wait.

For opt-in rendering, install uploads into `GlVirtualAtlas`, upload each page
table with `set_table`, then bind each atlas with `bind_map` and enable the
matching channel with `GlMaterialProgram::bind_virtual_map` after `bind_surface`.
Prepare tables before binding textures. Use the streamer revision to avoid
rebuilding unchanged tables. The material and directional depth shaders filter
across page boundaries. Directional depth uses base color. Automatic editor
assignment remains open.

The sample dependency workflow test copies the checked-in OBJ, MTL and texture
files to a temporary project. It verifies material change detection, transitive
impact, reimport fingerprints and isolated dependency relinking. The optional
release scale benchmark replicates the courtyard model with shared dependencies.
It measures indexing, decoding and filesystem watching. See the
[bottleneck audit](production-bottleneck-audit.md) for results and limitations.

Watcher scans update the existing baseline in place. Two matching observations
are still required before a change is reported. Polling continues to inspect each
registered file, and content mode also reads files within its configured bound.

## Dependency snapshots

Export dependency snapshot in the editor's Tools menu to save the current
project registry as a read-only `.gana-dependencies` file. Select a content
source and choose Inspect dependency snapshot in Details to query it. The
snapshot includes the source and its transitive dependents. Re-export after
changing the registry. The editor displays up to 50 affected paths.

The command-line tool supports the same format.

```powershell
cargo run --release -p gana_assets --bin gana_dependency_index -- build REGISTRY INDEX
cargo run --release -p gana_assets --bin gana_dependency_index -- find INDEX textures/rock.png
cargo run --release -p gana_assets --bin gana_dependency_index -- affected INDEX 12
cargo run --release -p gana_assets --bin gana_dependency_index -- source INDEX 12
```

The snapshot keeps paths, forward edges, reverse edges and lookup tables on
disk. The reader caches up to 32 pages of 64 ID rows. Opening validates the
row table in a sequential pass. The affected result set occupies memory
proportional to the reachable graph. Export currently starts from the editable
in-memory registry. Snapshot inspection and export run on a background worker.
The snapshot does not replace the editable registry or update itself.

The editor indexes focused models in the background and shares registry
snapshots with its file watcher. Registry saves detect external changes using
the saved file's fingerprint. A byte-level change to the file requires
reloading or saving to a different path.
Registry snapshots share unchanged shards and dependency sets. Bulk edits can
still copy most of the graph.

## Disk-backed source catalogs

Build a read-only metadata index and query it without loading all source paths.

```powershell
cargo run --release -p gana_assets --bin gana_catalog -- build PATH_TO_CONTENT PATH_TO_INDEX
cargo run --release -p gana_assets --bin gana_catalog -- query PATH_TO_INDEX tree 0 30 model
```

Queries accept an offset, result limit and optional kind of `model`, `texture`
or `audio`. Records follow filesystem discovery order, which stays stable for
the saved index. Rebuild the index after source changes. Paths must be portable
UTF-8. The reader retains up to eight pages internally, plus a page-offset index.
Callers can retain returned pages longer. The index contains metadata only and
does not import source files.

In the editor, choose Open disk-backed asset catalog from the File menu or
command search. Select the index, then select its source folder. Content shows
the indexed records and loads the selected record into Details. Model import
and media inspection use the selected source folder. Search runs in a
cancellable worker and returns results in catalog order. Search results retain
record positions in memory. Rebuild and reopen the index after source changes.
Index all project models streams the catalog on a background worker and skips
media records. Cancellation discards unpublished registry changes.

## Audio and content browser

Open an asset folder in the editor to list models, textures and audio in the
Content browser. Select an audio source to preview it or attach it to the
selected scene object in Details. WAV and mono or stereo Ogg Vorbis (`.ogg`,
`.oga`) are accepted at 8–192 kHz. Other codecs in Ogg containers are unsupported.
Scene attachments and file previews use seekable file-backed streams. Save the
scene before attaching a file. External attachments are copied into the project.
The resident import API still decodes to PCM in memory with a 128 MiB source
limit and a 64 Mi-sample decoded limit. Vorbis samples outside the playback
range are clamped to [-1, 1]. See [buffered audio streaming](engineering-evidence/streamed-audio.md).

The generated `examples/assets/audio-tone.ogg` contains a synthetic 440 Hz tone
for decoder tests. The Rust decoder uses Lewton, with upstream license notices
in `vendor/registry`.

Inspect a local static model before importing it into a scene.

```text
cargo run -p gana_assets --bin gana_asset_inspect -- examples/assets/courtyard.obj
cargo run -p gana_assets --bin gana_asset_inspect -- examples/assets/pyramid.gltf --convert
cargo run -p gana_assets --bin gana_asset_inspect -- examples/assets/pyramid.gltf --convert --json
```

The inspector reports compatibility notices and external dependency fingerprints.
It exits with an error when a dependency is unavailable. `--convert` also runs
the static importer in memory and reports mesh counts and bounds. Neither mode
writes a scene or cache product. Notices are advisory and conversion can still fail.
`--json` emits a versioned report with notices, dependency fingerprints or
errors, and an optional conversion result. Mesh IDs are hexadecimal strings.
Source parsing errors are printed to stderr and may prevent report generation.

To validate supported sources across a folder, run the read-only project audit.

```text
cargo run -p gana_assets --bin gana_asset_audit -- examples/assets --json
cargo run -p gana_assets --bin gana_asset_audit -- PATH_TO_CONTENT --strict
```

The audit scans models, textures and WAV audio recursively, skipping symlinks.
It decodes each source and reports failures and import notices. The JSON report
uses relative paths and a version field. Exit status 1 indicates source failures
or advisory notices in strict mode. Status 2 indicates invalid arguments or a
scan failure. Other file types are ignored. Directory discovery runs in batches
without a fixed total entry count. The audit runs synchronously and retains its
catalog in memory. This check does not validate scene references
or runtime behavior.

Terrain layer images currently have a 256 by 256 pixel limit. The strict
`import_terrain_texture` API rejects larger decoded images. The optional
`import_terrain_texture_fitted` API downsamples within that limit, preserving
aspect ratio to integer pixel dimensions. Callers select color, data or normal
filtering through `TextureUsage`. The source file is unchanged. General image
decoder limits still apply. The editor's existing import behavior is unchanged.
The asset library can encode a decoded texture as a lossless RGBA PNG with
`encode_png_texture`.
To create a fitted PNG for the existing terrain importer, run

```text
cargo run -p gana_assets --bin gana_terrain_fit -- input.png output.png color
```

Choose `color`, `data` or `normal` for the map type. The output must be a new
PNG path. The command never overwrites the source or an existing output.
Oversized terrain imports report the actual dimensions and point to this command.
Add `--max-side 64` to fit within a smaller bound. Bounds from 1 to 256 are
accepted. Images already within the bound keep their dimensions.
Add `--dry-run` to report the decoded source and fitted dimensions without
writing an output file. The source must still be a supported, valid image.

Click Import in the Scene panel or press Ctrl+I. Choose a glTF, GLB or OBJ file. The editor adds a static mesh instance and opens the Assets list. Click an asset to place another instance. Use F to focus the selection.

The example at `examples/assets/pyramid.gltf` includes its buffer in the file. Imported meshes are stored once per content ID in the scene file. Instances share that geometry. Saving and reopening a scene does not require the original model files.

The scene text format has no fixed aggregate byte limit. Deleting an instance leaves its
imported mesh in the scene asset collection. Textures are encoded as hex, so
their saved size can be much larger than the source image. The core API
`scene_io::embedded_mesh_sizes` reports the exact serialized bytes per mesh,
including unused assets. It uses a temporary buffer as large as the largest
encoded mesh. These figures exclude terrain metadata and other scene records.

`Scene::remove_unreferenced_mesh` explicitly removes an unused mesh and its
scene-local source registration. It rejects object, terrain, vegetation and LOD
references. Callers must also supply references from separately stored documents
such as HLOD and checkpoint before removal. It never deletes source files.
There is no automatic cleanup or editor control for this API yet. External asset
storage and large-world scene sizing remain open work.

## Large glTF and GLB sources

GLB files are read by chunk. Inspection skips the binary payload, and import
transfers the binary buffer to the importer without copying the whole
container. External glTF buffers and GLB binary chunks may be up to 128 MiB,
subject to the existing 128 MiB combined buffer budget. JSON remains bounded
to 16 MiB. Image sources and geometry retain their existing limits.

GLB sources over 64 MiB use a streamed fingerprint for cache and reimport
workflows. The source is checked again before returning. External buffers are
still loaded into memory, and cached imports retain dependency snapshots.
This path does not yet provide demand-paged buffer views.

Run the large source regression tests with

```text
cargo test -p gana_assets --lib larger_than_legacy -- --ignored
```

The synthetic fixtures place a triangle beyond the old 64 MiB boundary.
They verify direct import, cache reuse and reimport fingerprints.

## Sectioned static models

Use File > Import mesh sections for a static glTF, GLB or OBJ model that exceeds
the single mesh vertex or triangle budget. Sections are independently placeable.
Triangle order, materials, textured UVs and imported normals are preserved.
glTF node transforms are baked into the geometry. OBJ smoothing is calculated
across section boundaries before partitioning. The editor adds all sections as
one undoable operation.

Imported sections retain a link to the original file. Select any section and
use Reimport source or Relink source to update the linked group in one undoable
operation. Existing instances retain their transforms. Section correspondence
uses import order, so review placement if the source was reordered. A changed
section count or identical output meshes during reimport is rejected without
changing the scene. Initial imports with identical meshes create baked instances
and show a notice because those instances cannot be linked independently.
Affected LOD chains need rebuilding. Dependency-directed editor reimport and
`gana_model_reimport_plan` also update section groups together. They check source
and dependency fingerprints before refreshing the registry. The CLI verifies
changes in memory and does not write the scene or registry. Section groups are
processed individually to bound queued results.
Save with File > Save scene as bundle for larger scenes. To generate a bundle
outside the editor, run

```text
cargo run -p gana_assets --bin gana_model_sections -- INPUT.obj NEW_BUNDLE_DIRECTORY
```

Open the resulting directory with File > Open scene bundle. The destination
must be new. The generated bundle retains the canonical source path for
reimport. Use Relink source if its location changes. If sections share an
identical mesh ID, the CLI warns and writes baked instances without links.
Automatic project reimport requires the source to be inside the open project.
This path supports static glTF, GLB and OBJ geometry. Skinned and morph models use
the character workflow. OBJ statements stream from disk, while section conversion
retains source attributes and converted geometry in memory. The sectioned OBJ
path accepts up to 4 million positions, UVs, normals or expanded vertices and
6 million triangles. These are conversion safety limits. glTF accessors and
source buffers retain their existing validation limits. Output sections remain
resident until placed or saved. Demand paging is still open.

## Wavefront OBJ

OBJ statements are read incrementally, including for inspection and large
source imports. Sources over 64 MiB use a streamed fingerprint and a separate
cache key version. Cached import and reimport check the source fingerprint again
before returning the result. Physical lines and continued statements are bounded
to 1 MiB. Mesh vertex and triangle limits still apply. Material dependencies are
snapshotted in memory with their existing limits. glTF and GLB retain their
current source limits.

Run the large OBJ regression explicitly with

```text
cargo test -p gana_assets --lib streamed_obj_exceeds_legacy_source_limit_and_reuses_cache -- --ignored
```

The synthetic fixture exceeds 64 MiB using comments and checks import, cache
reuse and reimport fingerprints. It does not establish support for meshes
exceeding the vertex or triangle limits.

Import `examples/assets/courtyard.obj` from the repository to try a concave textured polygon. Keep its MTL and PNG beside it. OBJ import supports positions, two-component UVs, explicit normals, positive and negative indices, and simple polygons with up to 128 corners. It triangulates concave polygons. MTL supports Kd, Ke, Ns, Pr, Pm, d and local PNG map_Kd and map_Ke. The norm extension supplies a tangent-space normal map. map_Pr and map_Pm supply linear roughness and metallic values from the red channel. The importer packs them into the engine's green and blue channels. Both maps must have matching dimensions. A missing map uses a neutral channel. Explicit Pr, Ns and Pm factors multiply the maps. Smoothing groups generate area-weighted normals across UV seams. Explicit normals take precedence. Texture options and other MTL maps are unsupported. Height maps declared with bump or map_Bump are not converted to normals. Without an explicit factor, a supplied roughness or metallic map uses a factor of 1. Emission maps multiply the Ke factor. Inspect source dependencies to see compatibility notices for ignored OBJ and MTL features. Dependencies must remain inside the source folder. OBJ imports can be indexed, reimported and cached. Source, MTL and PNG changes invalidate the converted product. Run `cargo run -p gana_editor -- --obj-smoke-test` on Windows to check the example renders. Use `--obj-surface-smoke-test` to compare normal and emission map rendering on obj-surface.obj.

## Supported geometry

Additional static model formats can be registered through `ModelImporter` and
`register_model_importer` before scanning content or opening the editor.
Registered extensions appear in the model picker. Importers provide dependency
inspection and compatibility diagnostics and can override section import.
See the [importer registry evidence](engineering-evidence/model-importer-registry.md)
for fingerprinting and current limitations.

The following details apply to glTF and GLB.

- glTF 2.0 JSON and GLB 2.0
- Static triangle primitives, with or without indices
- Float32 positions and vertex normals, and unsigned 8, 16 or 32-bit indices
- Interleaved position buffers and accessor offsets
- Node matrices and translation, rotation and scale
- Per-primitive base color, roughness and metallic factors
- Base-color, normal, metallic-roughness, emissive and occlusion textures with a shared UV mapping
- Normalized 8/16-bit or float UVs, including `KHR_texture_transform` offsets, scales, rotations and UV set overrides
- PNG and JPEG images from a local relative path, base64 data URI or GLB buffer view
- External buffer files inside the model folder and base64 buffer data URIs

The default glTF scene is flattened into one mesh. Node transforms are baked into its vertices. When no scene is declared, root nodes are used. Meshes without nodes are imported at the origin.

## Current limits

PNG supports grayscale, indexed and color samples, including Adam7 interlacing. Sixteen-bit channels are reduced to 8 bits for RGBA8 storage. Normal scale is limited to -16 through 16. Texture wrapping must use repeat. All texture roles on a primitive must share one UV set and transform. Independent mappings are rejected with a diagnostic. Normal transforms require a nonsingular node transform. Alpha masking and texture blending have rendering limitations. Static import omits animation and requires character import for skinning and morph targets. Sparse accessors are supported. Compressed geometry and required extensions other than `KHR_texture_transform` are rejected. Triangles, strips and fans are supported.

The packed metallic-roughness map uses green for roughness and blue for metallic. Both channels are linear and multiply the material factors. Import `examples/assets/metallic-roughness-quad.gltf` to preview the map. On Windows, `cargo run -p gana_editor -- --metallic-roughness-smoke-test` compares rendered pixels with and without the map.

Mesh and source format limits still apply. Scene files have no fixed aggregate
byte limit. External buffer paths cannot leave the model folder.

Select an object and open Material in the inspector to edit its color, roughness and metallic factors from 0 to 1. Editing creates an object override for all its material slots. Reset restores the imported materials. Changes support undo and redo.

The viewport uses a lightweight per-pixel shader with a world-space directional light. Missing vertex normals use generated face normals. If the shader is unavailable, the editor logs the failure and uses the basic preview, which does not reflect scene lighting settings. Roughness and metallic appearance are approximate. A physically based GPU renderer, additional texture maps, mipmaps, an external asset cache and level-of-detail generation are planned. Color factors remain editable on textured objects.

On Windows, `cargo run -p gana_editor -- --lighting-smoke-test` checks that changing the light changes a rendered pixel. To measure CPU mesh preparation, run `cargo run --release -p gana_core --example lighting_bench -- 50`. This measures mesh construction and normal assignment on a generated 80,000-triangle grid and excludes GPU rendering and input allocation.

On the Windows development PC, 50 release runs measured 0.546 ms median for flat meshes and 0.624 ms for meshes with vertex normals. These figures cover CPU preparation only.

On Windows, `cargo run -p gana_editor -- --shadow-smoke-test` checks a shadow pixel. Run `cargo run --release -p gana_editor -- --shadow-bench` to compare cached and rebuilt shadow maps across 100 cubes. The benchmark includes editor drawing and a GPU finish per frame.

On the Windows development PC with NVIDIA OpenGL 4.6, 30 release frames measured 0.660 ms median with a cached map and 0.771 ms when rebuilding. The rebuild maximum was 20.448 ms. These small-scene timings include the full preview and do not establish large-world performance.

The shadow benchmark also runs each quality level. One Windows run measured cached/rebuilt medians of 0.762/0.942 ms for Low, 0.802/0.871 ms for Medium and 0.760/0.960 ms for High. These short runs include timing noise and do not establish a reliable ranking. The shadow smoke test checks all three resolutions.

Try `examples/assets/textured-quad.gltf` with Ctrl+I, then press F to focus. For a normal-map example, import `examples/assets/normal-quad.gltf`. On Windows, `cargo run -p gana_editor -- --normal-smoke-test` checks shader initialization and OpenGL errors.

For smooth shading, import `examples/assets/smooth-sphere.gltf` and press F. Run `cargo run -p gana_editor -- --smooth-smoke-test` on Windows to check shader initialization.

To check texture upload on Windows, run `cargo run -p gana_editor -- --texture-smoke-test` from the repository root.

## Local conversion cache

The Windows editor automatically caches glTF, GLB and OBJ imports in a local cache under `%LOCALAPPDATA%\Gana\cache\imports`. The status bar reports whether a product was built, reused or bypassed. External buffer and image contents are fingerprinted along with the source. Changes invalidate the product. An unreadable or corrupt product is rebuilt; an unavailable cache does not prevent a valid import.

The cache is disposable. Scenes still embed imported meshes and can be opened without the cache or original source. All declared local image and buffer URIs are tracked conservatively. An unavailable unused dependency can cause a cache bypass.

Select an imported object and search for Reimport source with Ctrl+P to refresh all instances of its mesh. Use Relink source to choose a moved file and rebuild from it. Both operations support undo and redo. Scenes store the original source path, which can reveal local folder names if the scene is shared. The embedded mesh remains usable if the source is missing. Older scenes without source links remain readable but cannot use these commands. File watching and automatic refresh are planned.

Inspect source dependencies lists the declared external buffers and images with their current fingerprints or read errors. It does not convert the mesh. Embedded data is omitted, and the dialog displays up to 50 entries. Paths outside the model folder are rejected.

To compare direct and cached conversion in release mode, run

```sh
python tools/make_cache_benchmark.py target/cache-fixtures
cargo run --release -p gana_assets --example cache_bench -- target/cache-fixtures/grid.gltf target/cache-bench 10
cargo run --release -p gana_assets --example cache_bench -- target/cache-fixtures/texture.gltf target/cache-bench 5
```

On the Windows development PC, a short release run measured direct/cached medians of 2.778/2.910 ms for the generated grid and 29.048/9.649 ms for the generated 1024-pixel texture. The small smooth sphere measured 0.159/0.277 ms. Cache hits can be slower for simple meshes. These are local CPU and disk measurements, with no GPU upload or production-scale guarantee.

## Checks

Run `cargo test --workspace` for importer, scene round-trip and mesh picking tests. On Windows, run `cargo run -p gana_editor -- --asset-smoke-test` from the repository root to render the example and close the window automatically.

To measure import time on a representative model, run

```sh
cargo run --release -p gana_assets --example import_bench -- examples/assets/pyramid.gltf 100
```

The sample is only a smoke test. Use production-sized models when comparing import performance.

On the Windows development PC, 100 release imports of the five-vertex example measured 0.098 ms median and 0.340 ms maximum. This includes file reading and conversion. No large-model or GPU performance claim follows from this sample.

The 8 by 8 textured quad measured 0.101 ms median and 0.234 ms maximum over 100 release imports on the same PC. This measures import and decoding, excluding GPU upload.

The normal-mapped quad measured 0.114 ms median and 0.279 ms maximum over 100 release imports. Larger assets and GPU frame times still need separate measurements.

The smooth sphere measured 0.152 ms median and 0.343 ms maximum over 100 release imports on the Windows development PC. This small sample excludes GPU rendering.

## Mesh levels of detail

Select an imported mesh and use Generate mesh LOD in command search. The editor tries progressively coarser grids until it finds a valid reduction. Simple meshes or meshes with many locked boundaries may not reduce. The generated mesh retains material bindings and texture data. Review its appearance from beyond the switch distance. Increase LOD distance and Decrease LOD distance adjust the threshold. Remove LOD chain leaves the generated asset available in the browser. Reimporting a changed source removes its stale chain.

Run `cargo run --release -p gana_core --example lod_benchmark` for a CPU-only synthetic grid measurement. One Windows development run reduced 125,000 triangles to 3,046 in 41 ms. This does not measure rendering or visual quality.

For the generated 150 by 150 OBJ grid, a Windows release run of five imports measured 19.791 ms median direct and 3.582 ms cached. This synthetic CPU and disk test excludes GPU upload. Run `cargo run --release -p gana_assets --example cache_bench -- target/cache-fixtures/grid.obj target/cache-obj-bench 5` after generating the fixtures.

PNG imports validate chunk names and ordering, including consecutive image data, palette placement and transparency placement. Malformed files are rejected before texture creation.

## Tiled heightmap import

The command below creates a new scene bundle from a binary PGM or grayscale
PNG. It shares border samples between adjoining terrain fields. The source and
any input scene remain unchanged.

```text
cargo run -p gana_assets --bin gana_terrain_import -- ridge.pgm new_bundle --tile-side 257 --spacing 2 --height-range -20 120
```

Use `--dry-run` to inspect the dimensions and tile count. Use
`--scene EXISTING_SCENE_OR_BUNDLE` to append to a copy of a scene. The output
directory must not already exist. The source defaults to one unit per sample
and heights from 0 to 100 unless PGM comments specify Gana spacing and range.
Overrides apply to either format without resampling.

PGM supports 8-bit and 16-bit samples up to 4097 per side, with at most 256
terrain tiles per scene. PNG supports grayscale without transparency up to
1024 pixels per side and 8 MiB compressed. Grayscale 16-bit samples retain
their precision. PNG values are treated as data without gamma conversion.
Tile borders share heights and positions. Independently generated normals may
differ along borders. The command creates ordinary terrain objects and does
not create a world partition or preserve geographic coordinates. The editor heightmap dialog supports tiled imports as one undoable edit.

To combine terrain objects back into one 16-bit PGM, provide their scene object
IDs and a new output path:

```text
cargo run -p gana_assets --bin gana_terrain_join -- new_bundle joined.pgm 1 2
```

The objects must be unparented, unrotated and unit scale at Y=0, with matching
spacing and aligned sample grids. The command rejects gaps and mismatched
overlapping heights. It quantizes heights to 16 bits over the selected range.
Absolute X/Z translation is not stored in PGM. Existing output files are never
overwritten.

## Terrain seam inspection and editing

List object IDs and inspect shared samples before editing:

```text
cargo run -p gana_runtime --bin gana_terrain_seams -- list input_bundle
cargo run -p gana_runtime --bin gana_terrain_seams -- inspect input_bundle 1 2
cargo run -p gana_runtime --bin gana_terrain_seams -- check input_bundle 1 2
```

`check` exits with an error for mismatched heights. Omit the IDs to select all
terrain objects. Use explicit IDs if the scene contains unrelated terrain.
Repair into a new directory, choosing `average` or `lowest` by object ID:

```text
cargo run -p gana_runtime --bin gana_terrain_seams -- stitch input_bundle repaired_bundle average 1 2
```

Apply a world-space brush to an aligned selection in a new bundle:

```text
cargo run -p gana_runtime --bin gana_terrain_seams -- sculpt repaired_bundle edited_bundle smooth 0 0 5 0.5 1 2
```

Modes are `raise`, `lower`, `smooth` and `flatten`. Coordinates are X and Z.
Smooth and flatten strength is between 0 and 1. Flatten samples the height at
the brush center. Each output directory must be new. Replaced assets remain
in the bundle for reference safety, so repeated edits can reach the terrain
asset limit. The core API offers explicit cleanup with protected mesh IDs.
These commands do not repair normal or paint discontinuities.

The paint commands below operate on shared layer weights.

```text
cargo run -p gana_runtime --bin gana_terrain_seams -- paint-inspect input_bundle 1 2
cargo run -p gana_runtime --bin gana_terrain_seams -- paint-stitch input_bundle repaired_bundle average 1 2
cargo run -p gana_runtime --bin gana_terrain_seams -- paint repaired_bundle painted_bundle 0 0 5 0.5 1 1 2
cargo run -p gana_runtime --bin gana_terrain_seams -- paint-check painted_bundle 1 2
cargo run -p gana_runtime --bin gana_terrain_seams -- normals painted_bundle normals.csv 1 2
```

Paint requires the same layer maps and tiling across the selection. Layer
indices range from 0 to 3. Each output directory must be new. The offline
checker can inspect weight seams and layer compatibility with `--seams --paint`.
It does not validate rendered appearance.

The `normals` command exports shared-border gradients as CSV for inspection.
Heights must already match. The CSV path must be new. Exporting does not modify
the input bundle or enable runtime seam groups automatically.

Use `gana_terrain_seams groups INPUT [OBJECT_ID ...]` to list connected
tiles and their height mismatch counts. Edge and corner contacts connect
tiles. Isolated tiles are omitted. The selected tiles must share a sample
grid and spacing. The command leaves the input unchanged.

## Terrain normal and regression checks

Estimate differences between tile-local heightfield normals at shared samples:

```text
python tools/check_terrain_bundle.py bundle --seams --normals --normal-tolerance 1 --max-findings 20
python tools/compare_terrain_bundles.py before_bundle after_bundle --seams --paint --normals --fail-on-regression
```

Normal estimates use the heightfield's local finite differences. They do not
include normal maps, transforms outside the supported aligned layout, or GPU
shading. The tolerance is in degrees. The checker returns status 1 for
differences above the tolerance. A regression comparison reports increases in
raw seam counts, maximum differences, missing cells and connected-group count.
Use `--object` to compare the same IDs in both bundles. Counts can increase
when the selection grows, so compare like workloads.

Add `"paint": true` and `"normal_tolerance_degrees": 1` to a suite entry
with `"seams": true` to enforce these checks in a terrain suite.

The ignored `benchmark_terrain_seam_inspection_and_stroke` test measures
100 inspections and one smooth stroke on a synthetic 257 by 257 heightmap
split into 16 tiles. The stroke timing includes mesh regeneration. Run it with
`cargo test -p gana_core --lib --release benchmark_terrain_seam_inspection_and_stroke -- --ignored --nocapture`.
No timing baseline has been recorded yet.

## Offline terrain bundle checks

The Python tools can inspect existing version 54 bundles without building the
engine or modifying the bundle. Run:

```text
python tools/check_terrain_bundle.py bundle --seams --require-rectangle --max-findings 20
python tools/check_terrain_bundle.py bundle --seams --object 1 --object 2 --json
python tools/check_terrain_bundle.py bundle --channels --json
python tools/compare_terrain_bundles.py before_bundle after_bundle --fail-on-change
python tools/check_terrain_suite.py terrain-suite.json
```

The audit checks referenced document fingerprints, identities, dimensions and
size budgets. It reports retained document sizes. Seam inspection checks
height samples on aligned, unparented, unit-scale objects at Y=0. It reports
edge-connected groups and missing grid cells in the selection's bounding
rectangle. A single tile has no shared samples. Add paint and normal checks as described
above. The tools do not validate complete meshes, material
data or runtime behavior. Use the engine's bundle loader for full validation.

Add `--channels` to decode and validate height samples, paint weights and
layer map records for every referenced terrain document. The report includes
document and sample counts. This check does not regenerate or verify mesh
content IDs. Set `"validate_channels": true` on a suite entry to enable it
without requiring seam inspection.

Suite entries also accept `max_retained_documents` to limit unreferenced
terrain files and `max_findings` (0-1000, with `seams` enabled) to include
bounded locations for height, paint and normal mismatches. Counts still cover
all mismatches.

Set `baseline` to a bundle directory relative to the suite file to report
terrain revision and placement changes. With a baseline, `fail_on_change`
fails on either kind of change. Optional `max_referenced_growth_bytes` and
`max_retained_growth_bytes` limit increases against the baseline. Decreases
are allowed. With `seams` enabled, `fail_on_seam_regression` compares seam
and coverage metrics against the baseline. It flags increases in counts,
maximum differences and disconnected groups. Both bundle paths must remain
within the suite directory. Compare equivalent tile selections for meaningful
results.

Use `--channels` with `compare_terrain_bundles.py` to inspect revised documents
sample by sample. The report includes changed height and paint sample counts,
maximum height delta and layer definition changes. Different grids are
reported without pairing samples. Added and removed meshes are listed
separately. Set `compare_channels` in a suite entry with a baseline for the
same report. Only revised common documents are decoded by this comparison.

The comparison tracks terrain document revisions and object placement changes
by scene-local ID. It does not compare unrelated scene properties. The
`--fail-on-change` option exits with status 1 for a terrain revision or
placement change. An invalid input exits with status 2.

An example suite file beside the bundle directories is:

```json
{
  "bundles": [
    {
      "name": "ridge",
      "path": "ridge_bundle",
      "seams": true,
      "require_rectangle": true,
      "max_referenced_bytes": 10485760,
      "max_samples": 1000000,
      "max_documents": 256,
      "max_retained_bytes": 0,
      "max_retained_documents": 0,
      "baseline": "previous_ridge_bundle",
      "max_referenced_growth_bytes": 1048576
    }
  ]
}
```

Paths are relative to the suite file and must stay inside its directory.
Optional `objects` selects terrain object IDs when `seams` is enabled.
The sample and document budgets count active terrain documents once, including
documents shared by multiple scene objects. They exclude retained revisions.
The suite exits with status 1 for failed checks and 2 for invalid configuration.
The single-bundle checker exits with status 1 for mismatched seams or a
requested rectangle with gaps, and 2 for invalid input.

## Repeatable terrain fixtures

Generate a new local corpus of ridge, basin, saddle and stepped binary PGM
heightmaps, then verify the files and regenerate their hashes from the seed:

```text
python tools/generate_terrain_corpus.py new_corpus --width 513 --depth 513 --tile-side 257 --seed 42
python tools/verify_terrain_corpus.py new_corpus --recompute
python tools/inspect_terrain_heightmap.py new_corpus/ridge.pgm --tile-side 257 --require-budget
```

The generator writes only to a new directory and records settings and SHA-256
hashes in `terrain-corpus.json`. Use `--dry-run` to inspect the plan first.
The single-file generator also accepts 8-bit output and custom spacing and
height ranges. Large maps may fit the PGM format while exceeding the scene
bundle's sample budget. The plan and inspector report this separately.

The inspector reports the largest adjacent height step across planned tile
boundaries. It does not predict a seam mismatch because adjacent samples can
legitimately differ. Corpus verification checks hashes and metadata, with
`--recompute` additionally checking deterministic generation. These checks
do not exercise the Rust importer or renderer.

### Projected elevation GeoTIFF

The editor Import heightmap dialog and `gana_terrain_import` accept uncompressed,
LZW-compressed and Deflate-compressed single-band classic GeoTIFF elevation rasters with square north-up pixels and
projected meter coordinates. Supported samples are unsigned 8-bit, signed or
unsigned 16-bit and 32-bit integers, and 32-bit floats. Tiled and strip storage
are supported. LZW and Deflate support integer horizontal prediction and floating-point
prediction. Other compression methods, rotation, geographic coordinates, missing
samples and declared non-meter vertical units are rejected with an error.

Pixel spacing and elevation values initialize the import options. Floating
samples retain their precision. The import centers the resulting terrain in the
scene. The CLI reports the source EPSG code and first sample coordinates when
available. Geographic placement and reprojection are not applied to the scene.
Use a GIS tool to reproject or fill missing values before importing unsupported
rasters.

~~~text
gana_terrain_import hanalei-bay.tif NEW_BUNDLE --dry-run
gana_terrain_import hanalei-bay.tif NEW_BUNDLE
~~~
