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

The player still renders a planar surface with animated normals. Water depth,
shore interaction, scene refraction and representative GPU cost remain open.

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

The player does not yet sample opaque depth or color for refraction, shoreline
foam or screen-space reflections. Transparent instances are sorted by bounds
center, so intersecting surfaces can still produce ordering artifacts.
