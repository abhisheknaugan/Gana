# Standalone player

Enable the environment background in the scene to render the procedural sky
in the Windows player and streamed world preview. The pass follows camera
orientation and scene exposure. Static clouds and the sun use the same shader
as the editor. Height fog settings are saved with the scene and applied to
shaded geometry in the Windows player. Set them under Environment lighting,
Height fog. Density zero disables fog. Weather transitions and matched visual
capture qualification remain open.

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
and Enter to navigate them. Escape stops an active cinematic and returns to
the normal camera. Press Escape again to close the player. Skipping does not
fire future cinematic markers.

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
contain zero cells. The preview is read-only. Use the separate gameplay mode to run the static
world subset

```powershell
cargo run -p gana_player -- --world path/to/world --world-play
cargo run -p gana_player -- --world path/to/world --world-play --headless-ticks 120
```

Gameplay uses the authored player start and the normal movement controls.
It streams meshes, terrain and box collision, including triggers and
mesh ray queries. Simulation waits while cells load. A nearby-cell check stops
play if required collision data cannot fit within the residency limit.
The current local coordinate range is 100 km from the origin.

Load a validated world layer document when starting gameplay

```powershell
cargo run -p gana_player -- --world WORLD --world-play --world-layers LAYERS
cargo run -p gana_player -- --world WORLD --world-play --world-layers LAYERS --headless-ticks 120
```

Use `gana_world_layers` to inspect or edit the document. Invalid layers or
conflicting source changes stop startup. Layer overrides are applied before
collision is used. Quick saves store the layer stack and resolved overrides
in the same slot. Restoring a layered save validates both against the source
world. Legacy saves restore their overrides without a layer stack. The combined
save must fit the 16 MiB slot limit.

## Headless layer regression scripts

Run a versioned script against a loaded layer stack. The tick count is the
simulation budget. Events run in file order before the specified tick, including
events at the final tick boundary.

```powershell
cargo run -p gana_player -- --world WORLD --world-play --world-layers LAYERS --headless-ticks 120 --layer-script SCRIPT --checkpoint-dir SAVES --world-id 2a
```

An example script follows. IDs must exist in the loaded stack.

```text
gana-layer-script 1
at 0 edit
disable 1
rename 1 Alternate arrival
end
at 0 expect-disabled 1
at 10 undo
at 10 expect-enabled 1
at 20 redo
at 20 save alternate
at 30 edit
enable 1
end
at 40 load alternate
at 40 expect-disabled 1
```

Edit blocks accept enable, disable, move ID INDEX, rename ID NAME and remove
ID. Each block validates and installs atomically. Undo and redo fail when no
entry is available. Expectations fail on a missing ID or an unexpected state.
Save and load require the checkpoint directory and a nonzero hexadecimal world
ID. Loading clears edit histories and restores the saved play state, while the
script clock continues. A failed event stops the run and reports its tick.
Earlier events remain applied. Scripts are limited to 1 MiB, 4,096 events and
4,096 edit operations. Blank lines and lines starting with # are ignored.

Re-export older world directories before gameplay. Catalog version 2 includes
box collider extents in the streaming bounds. Older catalogs remain readable
for inspection when their bounds cover their cells.

Global UI, localization and graphs can run across cell changes. Graphs can
handle UI clicks, change locale and sun intensity, emit signals, set object
visibility and handle object interactions. Visibility is retained when an object
unloads and returns. Hidden objects remain collidable, as in the editor.
Scene cameras and cinematic graph actions are supported. The player streams
around both the character and the active camera. Camera cuts can pause
presentation while nearby cells load. Cinematic playback and marker events
survive cell changes. Both observers share the residency budget.

World export validates graph object references and writes a bounded
`world.gana-graph-objects` index. Re-export older worlds with object-specific
graphs. The player checks indexed ownership as cells load. World export plans
include the index size. Graph-driven rendering currently bypasses HLOD proxies
so hidden objects cannot reappear through a proxy.

Audio emitters and reverb zones follow resident cells. Unchanged voices keep
their playback cursor across cell changes. Eviction stops the voice, and
SceneStart emitters start again when they re-enter. Particle emitters retain
live particles while resident and restart on re-entry. Vegetation profiles and
species meshes are stored globally, with sites regenerated against resident
terrain in budgeted updates. Re-export worlds created before vegetation was
included in the global scene.

Dynamic boxes can cross cell boundaries. Their authored source cell stays pinned
while the body is near the player, camera or another active body. Collision
cells around the moving body are also pinned. When both source and body leave
the active regions, the body pauses in a bounded cache and resumes on return.
Pins share the normal streaming budgets. The player rejects movement exceeding
its horizontal collision lookahead or the 64-observer limit. Authored distance
limits must connect objects in the same cell. Runtime changes to constraint
topology are unsupported. Re-export older worlds containing moving boxes to
include their full cell coverage. Streamed play checkpoints store
resident and suspended box states and solver settings. Restore at a frame
boundary and apply the returned world changes through the streaming host.
The combined body cache is limited to 4,096 bodies. The Windows player
coordinates origin shifts with spatial audio and particles.

Global camera and timeline definitions must remain unchanged during streaming.
Export Player still produces a scene package. Full streamed gameplay and
large-world release validation remain open under V1-11 and V1-23.

The Windows rendering fixture can be run on an interactive OpenGL machine

```powershell
cargo test -p gana_player --test world world_preview_gpu_smoke -- --ignored
```

The fixture checks that streamed geometry reaches the framebuffer.

The streamed gameplay rendering fixture can also be run on Windows

```powershell
cargo test -p gana_player --test world streamed_gameplay_gpu_smoke -- --ignored
```

The streamed window rebases local coordinates when the character moves more
than 2,048 units from its current origin. Cell queries remain in world coordinates.
The gameplay GPU smoke fixture starts beyond this threshold and exercises
particle rendering after the shift. Headless callers can explicitly coordinate
rebasing through `StreamedGame::rebase_at_character`.

## Headless world checkpoints

`StreamedGame::edit_world_transforms` applies validated authored transform
overrides using a bounded `WorldChangeHistory`. Undo and redo schedule the
resident scene and collision refresh. Call `sync` before advancing simulation
after an edit, or use `advance_ticks` to wait for the refresh.

`save_headless_checkpoint` saves the play state, current origin and active
overrides together in a `SaveStore` slot. `load_headless_checkpoint` checks the
caller-supplied world identity, installs the overrides and restores the session.
It clears the supplied edit history only on success. Sync before resuming.
Use `SaveRecovery::AllowBackup` to opt into backup recovery.

These helpers assume there is no external audio or particle playback. The
interactive window must coordinate its audio lock, particles and listener
through the effect-aware origin APIs. Transform overrides must remain inside
their authored cell coverage. Other kinds of world edits are still open.

## Streamed HLOD proxies

Bake a new proxy directory from an exported world, then pass it to streamed play.

```powershell
cargo run --release -p gana_runtime --bin gana_world_hlod -- WORLD NEW_HLOD_DIRECTORY 150 --grid 32
cargo run --release -p gana_runtime --bin gana_world_hlod -- WORLD NEW_HLOD_DIRECTORY 150 --hierarchical --grid 32
cargo run --release -p gana_runtime --bin gana_world_hlod -- WORLD NEW_HLOD_DIRECTORY 150 --hierarchical --cross-cell --grid 32
cargo run --release -p gana_player -- --world WORLD --world-play --world-hlod NEW_HLOD_DIRECTORY
cargo run --release -p gana_player -- --world WORLD --world-play --world-hlod NEW_HLOD_DIRECTORY --distant-hlod
```

The distance is measured from the nearest conservative group bound. The optional
grid attempts conservative mesh simplification. The report shows source and proxy
triangle counts and the number of successfully simplified cells. A cell that
cannot be reduced retains its merged geometry. Existing output is never overwritten.

The bake groups static objects within each cell. Terrain, water, dynamic bodies
and their descendants are excluded. Cells with fewer than two or more than 256
eligible objects are skipped. Source changes invalidate the affected proxy and
the player uses original geometry until a new bake is supplied. The renderer
uses proxies for resident cells by default and disables them for graph-controlled scenes.
The Windows player loads and validates proxy files on a background worker.
It renders source geometry until the current resident scene and origin have a
prepared proxy tree. New requests supersede older work. A proxy error is logged
and source geometry remains available until the next scene change. The worker
caches proxy files with a 64 MiB serialized-size budget. This budget excludes
decoded and GPU allocations. The headless verification path remains synchronous.
The optional `--hierarchical` bake splits eligible cells with at least four
objects into two spatial child groups and a cell root. At intermediate distances
the children can replace their source objects. Farther away the root replaces the
whole cell. Smaller cells retain a single proxy. Both index versions are accepted.
Changes to any source invalidate the entire cell hierarchy. The optional
`--distant-hlod` flag also draws root proxies for unloaded cells. The worker
checks each source cell against the bake before drawing it and omits cells with
persistent overrides. A failed distant proxy is logged and other cells continue.
These proxies have no collision, terrain, water, effects or gameplay state.
The planner refreshes on 128-unit camera-region changes and considers bounds
between 420 and 1500 units from the region center. It attempts at most 32 baked
cells and limits unique distant mesh estimates to 64 MiB. Source decoding and
the proxy cache use additional memory.

The optional `--cross-cell` bake adds roots for groups of up to four adjacent
cells on a fixed 2-by-2 grid. With `--distant-hlod`, the player selects a
region root only when every baked member has a validated cell proxy and the
camera is beyond the root threshold plus its bounding radius. The threshold is
the larger of four times the bake distance and twice the cell size. Partial
regions, changed members and damaged roots fall back to individual cell proxies.
Groups exceeding mesh size limits are skipped during baking. Resident cells
continue to use the normal per-cell hierarchy.

The synthetic latency probe can be run with
`cargo test --release -p gana_player --test world distant_hlod_latency_benchmark -- --ignored --nocapture`.
It compares resident-only preparation with 32 distant proxies over seven runs.
On the Windows development machine, the warm upper median was 1.52 ms and 3.06 ms
respectively. The first samples were 1.54 ms and 6.09 ms. These timings include
1 ms polling and measure preparation latency, including snapshot creation.
The fixture uses simple triangles and does not measure rendered frame time.

Run `cargo test --release -p gana_player --test world cross_cell_hlod_latency_benchmark -- --ignored --nocapture`
to compare 32 cell
proxies with 16 region roots. On the Windows development machine, warm upper
median preparation was 3.04 ms and 3.05 ms respectively, including 1 ms
polling. First samples were 5.69 ms and 7.42 ms. This measures synthetic
preparation latency and object counts. GPU draw time remains unqualified.

## Speed probe

`gana_speed_verify WORLD TILES SPEED` drives the reference grid through streamed
collision at a specified controller speed. Add `--hlod DIRECTORY` to exercise
proxy selection and `--max-cell-bytes BYTES` to enforce an estimated resident
cell budget. The JSON report includes measured horizontal speed, origin shifts,
scene installations and HLOD selection counts. The probe restores the previous
controller speed after completion or failure. It runs headlessly and does not
simulate a vehicle or measure GPU allocations. See the [reference world guide](reference-world.md).

`gana_vehicle_verify WORLD TILES SPEED [--hlod DIRECTORY] [--max-cell-bytes BYTES]` drives a
kinematic bicycle controller around the reference grid and back. Speed is
limited to 2 through 100 units per second. The JSON report includes ground
contact, blocked ticks, origin shifts, scene installs and estimated resident
cell bytes. This headless check requires static collision and does not measure
rendering, tire dynamics or GPU memory. With `--hlod` it also reports resident
proxy selection at the vehicle pose. Graph-controlled scenes reject this option.

## Interactive streamed checkpoints

Enable quick save and load explicitly when opening a streamed world.

```powershell
cargo run -p gana_player -- --world WORLD --world-play --checkpoint-dir SAVE_DIRECTORY --world-id 2a
```

F5 saves the `quick` slot and F9 loads it. The window title reports the result.
Use a stable, unique nonzero hexadecimal world ID for each world and keep it
unchanged across launches of that world. The caller chooses the save directory.
The player loads the primary slot; backup recovery remains available through the
save API. The save includes supported play state, the origin and transform
overrides. The window restores view direction, waits for streamed collision and
recreates resident particles and audio after loading. Their playback clocks
restart. Checkpoint operations and immediate collision preflight use synchronous
file IO and can briefly stall the window and audio worker.

The Windows `--smoke-test` with these checkpoint options exercises save and load
using a unique `smoke-` slot in the supplied directory. It leaves the test save
there. Use a temporary directory for smoke runs.

## Static streaming cost

The snapshot rebuild currently reconstructs collision and terrain indexes when
residency changes. Measure this cost on representative worlds before setting a
release budget. A synthetic Windows debug run with 256 boxes took 17.359 ms
for 10 rebuilds on an AMD Family 25 Model 97 processor. This excludes IO,
rendering and terrain. Results vary by machine and build profile.

```powershell
cargo test -p gana_player --test world streamed_static_snapshot_rebuild_benchmark -- --ignored --nocapture
```

## GPU payload diagnostics

The Windows world preview title reports estimated GPU payload and texture
evictions. The player smoke test prints a payload estimate. The estimate covers
main and shadow mesh and instance buffers, vegetation, complete-chain textures,
the shadow depth image and optional clustered light buffers. It excludes driver overhead, other framebuffer
attachments and transient resources. Current-frame textures are protected from
automatic eviction. A working set larger than the texture budget still fails
with a budget error. Visible mesh retention can increase uploads at boundaries.

## Clustered local lighting

Add `--clustered-lighting` to an interactive player launch or world preview
to enable the camera-centered light grid. The default uniform path selects up
to four point lights and four spotlights per view. The world preview title
shows the active path and omitted uniform lights or the cluster density and
payload. Player smoke output also reports the active path.

Outside the grid, the renderer uses uniform lights. If cluster preparation
fails, the player logs the reason and uses uniforms for the rest of the
session. The current grid has a 32 MiB payload budget. Local light shadows
and broad hardware qualification remain open.

## Frame profiling

Use `--profile-frames N` with an interactive scene or world to capture 1 to
10,000 rendered frames and close the player after the capture.

```powershell
cargo run --release -p gana_player -- --world WORLD --world-play --profile-frames 300
```

The player prints a CSV block to standard output and percentile summaries to
standard error. All times are in nanoseconds. `wall_ns` spans the main-thread
cycle through buffer swap, including waits for streamed gameplay. The first
preview sample can include startup waiting for a resident cell. `residency_ns`
measures main-thread world update or gameplay sync, including snapshot work and
repeated readiness checks. It excludes background worker execution.

`cpu_render_ns` measures rendering submission and `gpu_render_ns` measures the
elapsed GPU command interval, excluding presentation. GPU queries are collected
asynchronously. Blank GPU values mean the query ring was busy or the result did
not arrive before the final timeout.

`shadow_cpu_ns` measures the directional shadow pass, including cache checks.
The `shadow_gpu_ns` column reports its asynchronous GPU timestamp interval.
Blank values indicate unavailable or busy timestamp queries. Cached maps may
produce very small or zero intervals. The interval can include GPU idle time
while CPU preparation runs and does not measure GPU utilization.
The summary reports cumulative shadow cache reuses and refreshes. Shadow views
use a 32-texel world grid to allow reuse during nearby camera movements.
Changes to casters or the shadow projection still refresh the map.

The mesh, instance, texture and cluster columns report requested upload bytes,
CPU time in upload submission and submission groups. A mesh group includes its
vertex and index buffers, a texture group can contain multiple mip levels, and
a cluster group contains its updated buffers. Failed submissions can be counted.
These counters exclude allocation without initial data, GPU copies, uniform
updates, framebuffer storage and driver overhead. Upload CPU time is included
in render submission time. Use the same workload, build profile, hardware and
settings for comparisons.

Virtual texture profiles append preparation CPU time, requested and scheduled
pages, uploads, evictions, atlas upload bytes, table upload bytes and table
region counts. Atlas and table payload columns estimate allocated RGBA storage
and exclude driver overhead. Preparation time includes planning, polling and GL
submission without waiting for GPU completion. The counts exclude initial root
and table installation. A blank preparation time means no virtual texture pass
was recorded. The total GPU interval still includes rendering and any idle time
inside the command interval.

Profiles also report complete-chain texture resident bytes, budget, count,
cumulative evictions and pressure failures. These are estimated payload bytes
shared across the main and shadow passes and exclude driver overhead.
The coarsened texture count and maximum global mip bias expose the detail
trade-off made when combined visible UV patches exceed their atlas share.
The bias is additional to each mesh's screen-footprint and local budget choice.

Run the disk-backed moving reference with
`cargo test --release -p gana_player --test virtual_texture_profile moving_virtual_texture_profile_gpu -- --ignored --nocapture`.
It requires an interactive Windows OpenGL session and creates temporary texture
products. It reports observed work and CPU percentiles on the current device.

World captures also print streaming statistics to standard error. Queue time
measures submission to worker start, and worker time covers the loader call,
including failed or cooperatively cancelled work that started. Load latency
measures submission through successful installation. Percentiles use the most
recent 256 samples of each kind and include work before capture began. They
describe observed completed jobs, not pending or unpolled work.

Vegetation profiles append "vegetation_cpu_ns" and "vegetation_gpu_ns" to the CSV. The CPU value includes streaming, batch preparation, uploads and draw submission. The GPU value is the timestamp interval around that call, which can include GPU idle time while the CPU prepares work. It is not a GPU utilization measurement. Blank GPU values indicate an unavailable or busy timestamp ring, or a frame without vegetation. The summary reports sample count and percentiles. World previews without a vegetation pass report zero CPU time and a blank GPU value.

Run the interactive reference-scene check with "cargo test --release -p gana_player --test world vegetation_frame_profile_gpu -- --ignored --nocapture". It requires a Windows OpenGL session with timestamp support.

Vegetation profile CSV also reports pending and loaded chunks, tested and visible instances, and resident instance payload bytes. The dense reference check captures 180 frames and reports settled CPU and GPU p95 values after streaming converges. Run "cargo test --release -p gana_player --test world dense_vegetation_frame_profile_gpu -- --ignored --nocapture" on an interactive Windows OpenGL session.

For a repeatable moving scene capture, use "--profile-frames 180 --profile-traverse 300 0" with "--scene PATH". The two offsets are world X and Z units from the initial camera. The camera translates linearly over the rendered frames at fixed elevation relative to its normal pose. Simulation advances at 1/60 second per frame and interactive movement and pointer input are ignored. Escape still closes the player. This option is for scene captures and does not drive streamed world gameplay or move the character.

Run the dense moving reference check with "cargo test --release -p gana_player --test world moving_vegetation_frame_profile_gpu -- --ignored --nocapture". It requires an interactive Windows OpenGL session.

For a world with virtual material bindings, export a portable directory with
`cargo run -p gana_player --bin gana_world_export_portable -- SCENE_OR_BUNDLE NEW_DIRECTORY CELL_SIZE`.
Use `--asset-root DIRECTORY` when products live in a separate project folder.
The export verifies products before publishing. Windows world preview and
gameplay prepare virtual textures on a worker and install GPU resources over
multiple frames. Known manifests retain their cache across cell changes.
New manifests rebuild the registry. Representative GPU traversal qualification
remains open.
