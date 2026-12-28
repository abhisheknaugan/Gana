# Runtime directional shadow cascades

## Implementation

The Windows player uses three camera-centered orthographic shadow projections.
Their distance boundaries are 12, 45 and 180 world units. Each projection
covers 1.2 times its boundary to allow overlap. The shared material shader
blends across the last 10 percent of each range and fades the last range to
unshadowed lighting. Selection uses distance from the eye, so turning the
camera does not itself move the shadow anchor.

The player snaps the anchor to a grid derived from the near projection.
An unchanged anchor, lighting, scene revision and terrain state can reuse
the atlas. Each cascade has its own terrain preparation cache and uses its
own projection and radius. A refresh submits the scene once per cascade.
The atlas is cleared once before the three tile draws. Framebuffer, viewport,
depth and scissor enable state are restored after submission, including on
an error.

The shared shader uses a 3 by 3 depth comparison filter. Receiver-plane
correction uses world-position derivatives transformed by the selected
orthographic projection. Bias scales with the projection's depth per texel.
The single-map path remains available if atlas allocation fails.

## Cost and boundaries

At 512, 1024 and 2048 pixels per tile, the depth texture payload is 3, 12 and
48 MiB respectively. These figures exclude framebuffer overhead, driver
allocation, scene buffers and terrain caches. The atlas is three tiles wide,
which can exceed a device's maximum texture dimension. Allocation failure
falls back to one map at the requested resolution.

The current cache invalidates the whole atlas on a relevant change. Geometry
is submitted for all three cascades during a refresh. Independent cascade
invalidation, caster bounds and GPU timing on representative worlds remain
open. The 180 unit limit is the shadow coverage distance, not a world or
asset size limit. Distant shadows currently fade out.

The editor has a separate shadow implementation. Matching editor and player
images under motion and qualification of thin geometry, grazing light and
large terrain scenes remain open. No claim of production frame time or
artifact-free rendering follows from the smoke tests.

## Verification

Run `cargo test -p gana_runtime --lib` and
`cargo test -p gana_player` for projection and cache tests.
Run `cargo run -p gana_runtime --example gl_draw_smoke` on Windows with
OpenGL 3.3 or newer for atlas tile selection and the existing material
readback checks. The exported player package smoke test also exercises the
runtime shadow cache and virtual texture path.

The local Windows GPU smoke and exported player package smoke passed.
Representative motion captures and GPU timing remain required for the
[scalable lighting goal](../engineering-goals.tsv). See also the
[local reflection probe evidence](local-reflection-probes.md).

## Synthetic measurements

On a Windows RTX 4070 with driver 621.14, the release OpenGL smoke rendered
1,024 small triangles into 512-pixel shadow tiles. Ten measured iterations
followed two warmup iterations, with alternating order and a glFinish before
and after each sample. One tile took 0.235 ms median and 0.481 ms maximum.
Three tiles took 0.265 ms median and 0.583 ms maximum. This includes CPU
submission and GPU completion. The same projection and geometry were used
for each tile, so this does not estimate a representative world frame.

Run `cargo run --release -p gana_runtime --example gl_draw_smoke -- --shadow-benchmark`
to repeat the synthetic comparison. Driver scheduling and background GPU
work can affect these short samples.

The release projection fixture recorded 99,888 reuse opportunities out of
100,000 positions at 0.001 units per step, compared with zero for exact
positions. Projection construction took 14.105 ms with snapping and
12.602 ms without snapping in one run. This measures projection construction
and equality checks, not the runtime cost of refreshing a shadow map.
Run `cargo test -p gana_player --release shadow_grid_reuse_benchmark -- --ignored --nocapture`
to repeat the fixture.
