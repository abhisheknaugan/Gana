# Local reflection probes

## Implementation

The OpenGL runtime can capture six views into an RGBA16F atlas and sample
them for local, box-projected material reflections. The probe is explicitly
refreshed. Static scenes do not incur six additional renders per frame.
The caller chooses the capture resolution, clip range, influence box and
allocation budget. The target reports its color and depth payload bytes.

`GlReflectionProbe::capture_scene` uses the production static mesh renderer,
camera frustum culling and scene lighting. A background callback can draw
the sky for each face. The installed probe is temporarily disabled during
capture to prevent sampling the target being written. The lower-level
`capture` callback supports specialized terrain and other passes. Its caller
must prevent feedback, clear the full attachment and restore any additional
graphics state it changes. Capture restores the default framebuffer and the
provided output viewport. Failed captures invalidate the probe.

The shader corrects reflection directions against the influence box and
fades at its boundary. Captures use GGX-prefiltered levels.
Non-power-of-two captures use the next lower power-of-two filtered atlas. Atlas edge
interpolation can still show seams. While a probe is active its atlas shares the
cloud lookup texture unit, so the fallback outside its box uses the broad
sky and ground colors.

The scene stores one optional probe. The Windows player captures it when the
scene settings change, then reuses the texture. Capture failure is logged and
the procedural environment remains active. The capture contains static mesh
assets, terrain prepared within the capture budgets, scene vegetation and the
procedural sky when enabled. Objects present in the scene are captured at
their current pose. The player refreshes on relevant motion and graph visibility
changes. Terrain preparation can defer work when capture budgets are exhausted.

The streamed-world preview also captures resident cells near the probe.
It compares their stable cell identities after residency changes and waits
250 ms for the relevant set to settle before refreshing. Unrelated cell
changes do not trigger a capture. A partial capture is possible when the
streaming budget cannot hold every cell in range. When no relevant cells are
resident, the preview uses the procedural fallback. Virtual texture detail
is not captured by this path.

Streamed gameplay uses the installed local scene for capture and the
world-coordinate catalog for cell selection. It follows the same settling
schedule as the preview. Origin shifts move the probe center with scene
geometry. The installed scene can contain only a subset of the capture range.
Vegetation uses an independent controller anchored to the world grid. It
generates up to two chunks per update until the selected residency is ready,
then culls and draws each face with the normal vegetation material path.
The previous atlas is retained during preparation when settings match. Generation follows the
vegetation profile's distance and residency selection, so distant foliage
outside that selection may be absent. Terrain collision setup and the six
capture renders remain synchronous.

In the editor, select Environment in the scene outline and choose Add
reflection probe in Details. Edit the position, half extents, clip distances
and face resolution there. Remove and edit operations support undo. Save the
scene to see the reflection in the editor viewport and Windows player.
The editor waits 250 ms after relevant scene edits settle, prepares foliage
incrementally and captures the atlas on the current GL context. Moving the
viewport camera reuses the atlas. Hidden objects are excluded from capture.
The previous atlas is cleared while edits settle. Capture failure is logged
and the viewport uses its analytic environment until the next relevant edit.

## Verification

Run `cargo test -p gana_runtime --lib --offline` for camera orientation and
input validation. Run `cargo run -p gana_runtime --example gl_draw_smoke --offline`
on Windows with an OpenGL 3.3 or newer context for framebuffer capture,
material readback, real scene mesh capture and failed-capture invalidation.
The smoke passed on the local Windows GPU. Workspace tests and strict Clippy
are also part of the change checks.

The Windows player capture lifecycle can be checked with
`cargo test -p gana_player authored_probe_is_captured_once_and_removed --offline -- --ignored --nocapture`.
Scene serialization, world partitioning and inspector undo have focused tests.
The streamed capture lifecycle can be checked with
`cargo test -p gana_player streamed_probe_captures_after_cell_load --offline -- --ignored --nocapture`.
The vegetation atlas comparison can be checked with
`cargo test -p gana_player vegetation_changes_reflection_atlas --offline -- --ignored --nocapture`.
The editor shader and capture path can be checked with
`cargo run -p gana_editor --offline -- --smoke-test --reflection-probe-smoke-test`.

The moving-object atlas comparison can be checked with
`cargo test -p gana_player moving_object_refreshes_reflection_atlas --offline -- --ignored --nocapture`.
The test moves a built-in cube and compares the captured pixels. Unit tests
cover movement thresholds, capture rate, visibility invalidation and cube
visibility refits. Gameplay capture respects graph visibility overrides.
Movement sampling occurs at most every 250 ms and movement-triggered captures
occur at most once per second. This scheduling bound does not establish a frame-time budget.

## GGX filtering

Power-of-two captures use a separate RGBA16F color target with levels through
the 3 by 2 atlas. The filter copies level zero and integrates 64 GGX
importance samples per texel at the remaining levels. Each sample selects
its source face by direction, including across face boundaries. The material
shader interpolates adjacent levels with independent face clamps. This avoids
sampling unrelated atlas tiles. Filtering near face boundaries remains an
approximation and can show seams. The filter uses a fixed sample count and
does not implement a full physically based BRDF integration.

The probe budget includes source color and depth plus all filtered color
levels. Matching resources are reused during player and editor refreshes.
Non-power-of-two captures are resampled to the next lower power-of-two filtered atlas.

Run `cargo test -p gana_player reflection_prefilter_crosses_faces --offline -- --ignored --nocapture`
for native orientation, cross-face and budget checks. Run
`cargo run -p gana_runtime --example gl_draw_smoke --offline`
for smooth and rough material readback.

## Synthetic timing

Run `cargo test -p gana_player reflection_prefilter_benchmark --offline -- --ignored --nocapture`.
This measures synchronized wall time for a cleared source atlas and the
prefilter, excluding scene rendering, allocation and shader compilation.
One warmup and five timed iterations on the NVIDIA GeForce RTX 4070 with
OpenGL 4.6 and the development build produced the following results.

| Face size | Median | Maximum | Payload bytes |
| --- | --- | --- | --- |
| 64 | 0.311 ms | 0.541 ms | 557,040 |
| 128 | 0.399 ms | 0.589 ms | 2,228,208 |
| 256 | 0.460 ms | 0.584 ms | 8,912,880 |

These short synthetic measurements do not qualify representative scene
capture costs or other hardware. The benchmark runs all faces and levels synchronously.

## Remaining work

Multiple overlapping probes, authored HDR environments, cross-backend parity
and representative GPU timing remain open.

Reflection captures now render one face per frame in the Windows editor and player. The player retains the published atlas until a replacement is complete. Filtering advances one mip level per frame after capture. Editor edits restart the candidate after the settling delay. Gameplay faces may reflect different simulation times.

GGX filtering now advances one mip level per editor or player update. The shared capture API also accepts an explicit mip budget for synchronous callers. The finished atlas is published after the final level.

The Windows player alternates published and retired reflection targets. When no other owner retains the retired target, the next refresh reuses its atlas, material program, sky program and terrain preparation cache. The editor retains its terrain preparation cache across capture steps. Changing settings or retaining an old target causes a fresh allocation.

The Windows player refreshes local reflections when scene lighting changes, at most once every two seconds after a completed capture. Each capture freezes its directional and environment lighting across faces. The previous atlas remains available until filtering completes. Local lights and moving geometry can still vary between faces.

Windows reflection captures also snapshot point and spot lights. Changes trigger the same two-second refresh cooldown as global lighting. Each face selects visible lights from the snapshot, while the published atlas stays available. Moving geometry may still differ between faces.

Gameplay reflection captures now retain a scene snapshot and visibility mask across faces. Motion tracking uses the capture-start baseline so changes during capture can trigger a later refresh. Scene snapshots retain shared mesh and terrain storage, with additional scene metadata and object storage during capture.
