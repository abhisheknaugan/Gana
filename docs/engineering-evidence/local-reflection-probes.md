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
fades at its boundary. It uses a single sample for sharp reflections and
a small face-clamped filter for rougher surfaces. This is an approximation,
with possible face-edge seams. While a probe is active its atlas shares the
cloud lookup texture unit, so the fallback outside its box uses the broad
sky and ground colors.

The scene stores one optional probe. The Windows player captures it when the
scene settings change, then reuses the texture. Capture failure is logged and
the procedural environment remains active. The capture contains static mesh
assets, terrain prepared within the capture budgets, scene vegetation and the
procedural sky when enabled. Objects present in the scene are captured at
their current pose. Later motion does not refresh the atlas. Terrain
preparation can defer work when the capture budgets are exhausted.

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

## Remaining work

Multiple
overlapping probes, authored HDR environments,
GGX prefiltering, cross-face convolution, cross-backend parity and representative GPU
timing remain open.

Power-of-two faces generate mip levels through the 3 by 2 atlas level.
The shader clamps each sample to the coarser level's face bounds.
The GPU downsample is a box-filter approximation and does not convolve
across faces. Non-power-of-two faces use the original five-tap shader.
The probe budget includes the additional color mip payload.

Run `cargo test -p gana_player reflection_mips_keep_faces_separate --offline -- --ignored --nocapture`
for native mip isolation and budget checks. Run
`cargo run -p gana_runtime --example gl_draw_smoke --offline`
for smooth and rough material readback.
