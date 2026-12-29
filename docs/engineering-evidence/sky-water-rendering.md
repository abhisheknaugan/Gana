# Sky and water rendering

The shared sky shader uses a warped cloud field and a directional density probe for cloud shading. Coverage and lighting controls remain scene driven. This is a procedural approximation and does not provide volumetric cloud scattering.

The runtime material renderer recognizes the built-in water mesh and samples the scene's authored wave spectrum in local coordinates. The shader filters waves smaller than a pixel and uses a water Fresnel reflectance of 0.02. Wave shapes are uploaded when they change. The Windows player supplies the play session's wave field and simulation time before rendering. Pausing freezes the field and explicit simulation steps advance it. Standalone preview callers without a session retain a realtime clock. The surface remains geometrically planar in this path.

Water also samples the procedural cloud field along the reflected direction using scene cloud coverage. The editor sky now binds its coverage setting. The procedural reflection has no scene geometry and may be expensive on large water surfaces.

## Verification

The editor `--sky-smoke-test` compiles and measures the shared sky shader. The `--runtime-tone-map-smoke-test` exercises water shading through the runtime scene renderer and checks that switching to an empty wave spectrum restores the original pixels. Both passed on the local NVIDIA OpenGL 4.6 context. Visual quality across other GPUs and large scenes remains unqualified.

## Wave phase precision

The core computes each temporal phase in f64 and reduces it to one turn
before converting to f32. The material shader combines that bounded offset
with the local spatial phase. The same phase calculation is used by CPU
water queries. The renderer writes phase data into stack storage and uploads
it only when the time or spectrum changes.

The Windows OpenGL pixel smoke checks repeated timestamps, visible motion,
and equivalent phases at zero and one billion seconds. Core tests compare
reconstructed GPU normals with CPU samples and reject invalid time and
output lengths. Run
`cargo test -p gana_core --release water_phase_packing_benchmark -- --ignored --nocapture`
for the synthetic 16-wave phase packing measurement.

The player renders a planar surface with animated normals. The later player
capture path adds screen-space refraction and a shoreline approximation.
Representative GPU cost remains open.

The release phase packing benchmark measured 6.568 ms for 100,000 frames
of 16 waves on the local Windows machine. It measures CPU phase preparation
only, with caller-owned storage. GPU upload and rendering are excluded.

## Player transparency

The Windows player now draws opaque geometry before back-to-front transparent
instances. The same path handles HLOD, visibility filtering and virtual textures.
It restores the previous blend factors, blend enable and depth-write state.
Compact render snapshots retain the scene's wave and lighting data without
copying the virtual texture binding catalog.

Opaque and transparent instances retain separate upload histories under a shared
payload budget. Repeating an unchanged ordered frame does not reupload either
pass. The GPU smoke checks this with transfer accounting.

Water transmits more of the existing framebuffer at near-normal angles and
becomes more opaque at grazing angles. An explicit opaque material override
still uses the opaque pass. The Windows GPU smoke checks transmission with
two background colors. Workspace tests and the packaged player smoke cover
the integrated path.

Transparent instances are sorted by bounds center, so intersecting surfaces can
still produce ordering artifacts.

## Player depth and refraction

The Windows world path copies opaque color and depth once per view when visible
water is present. The program reuses the capture textures until the viewport
changes. Perspective depth reconstructs view distance for absorption and a
shallow intersection foam approximation. Wave-normal perturbations displace the
refraction sample, and foreground depth rejects invalid samples. Explicit
material alpha still controls the composite. Orthographic projections retain
the surface-only path.

The GPU smoke compares captured and uncaptured water, viewport resizing, shallow
water and zero-alpha overrides. It also checks the capture payload estimate.
CPU tests reconstruct depth at translated camera positions. Screen-space
sampling cannot recover off-screen geometry or transparent objects behind water.
Representative GPU timing and moving-camera visual qualification remain open
under R06.

Set `GANA_WATER_CAPTURE_BENCH=1` when running the `gl_draw_smoke` example to
measure synchronized wall time. On the local RTX 4070, the debug build at
128 by 128 pixels measured 0.164 ms per surface-only frame and 0.199 ms per
capture frame over 64 frames after eight warm-up frames. The capture used
196,608 bytes of estimated payload. This small synthetic test includes CPU
submission and GPU completion and does not qualify production scene cost.

## Screen-space water reflections

Captured water traces the reflected direction against opaque scene depth and
samples the corresponding scene color. A short binary refinement improves hit
placement. Screen edges, distant hits, rough surfaces and missed rays fade to
the existing environment reflection. Off-screen and transparent geometry cannot
be recovered by this path. Orthographic views retain the surface path.

`WaterReflectionSettings` configures strength, world-space distance, thickness
and step budget on `GlMaterialProgram`. Zero strength disables the trace. The
default is 0.8 strength, 35 units, 0.35 thickness and 16 steps. The validated
step range is 4 to 24. Capture textures are shared with refraction.

The Windows GPU smoke renders an emissive wall reflected in water, compares
enabled and disabled pixels, and checks the missed-ray fallback. With the
optional benchmark enabled, a local 128 by 128 debug run measured 0.205 ms
for surface rendering, 0.242 ms for capture and 0.250 ms for reflection per
frame over 64 synchronized frames after warm-up. These synthetic wall times
include submission and GPU completion. They do not establish large-scene or
cross-device performance.

## Editor water integration

The Windows viewport uses the same depth trace, refinement, thickness
acceptance and edge confidence functions as the player. Its view-space
projection supplies the same depth reconstruction parameters. The viewport
also applies depth absorption and approximate shore foam. Its capture
allocation follows the device texture dimensions and available texture units
instead of a fixed pixel count. Allocation failure leaves the surface path
available.

The viewport reflection, depth rejection and refraction GPU smoke tests passed
on the local NVIDIA OpenGL 4.6 context. Reflection was exercised at all three
quality settings. The tests use a synthetic scene and do not establish
moving-camera quality or production GPU cost. The viewport and player retain
different surface shading and wave preview paths.
