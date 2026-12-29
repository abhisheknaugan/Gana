# Runtime directional shadow cascades

## Implementation

Editor and runtime shadow projections share a light basis. Its reference axis
keeps the usual solar arc through the vertical direction continuous, avoiding
the previous abrupt map rotation near overhead light. A fallback near the
positive and negative Z poles can still rotate the map. Tests sweep a full
solar arc and check orthogonality and continuity.

The Windows player uses three camera-centered orthographic shadow projections.
Their distance boundaries are 12, 45 and 180 world units. Each projection
covers 1.2 times its boundary to allow overlap. The shared material shader
blends across the last 10 percent of each range and fades the last range to
unshadowed lighting. Selection uses distance from the eye, so turning the
camera does not itself move the shadow anchor.

Each cascade snaps its anchor to a grid derived from its own projection.
A small camera move can refresh the near tile while retaining the middle
and far tiles. A shared caster snapshot invalidates all tiles when scene
geometry, visibility or relevant resources change. Each cascade has its own
terrain preparation cache and uses its own projection and radius.

The editor also rounds its fitted depth bounds outward to a grid of sixteen
light-space texels. This retains offscreen caster coverage while reducing
projection changes during small movements along the light axis. The depth
range can still change when a bound crosses a grid boundary.

The player clears only dirty tiles using the scissor rectangle. The full
atlas clear remains available for callers that redraw every tile. Framebuffer,
viewport, depth and scissor state are restored after submission, including
on an error. A failed submission discards the player cache, so the next
frame redraws the tiles.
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

Scene and resource changes still invalidate every tile. Independent caster
bounds and GPU timing on representative worlds remain open. The 180 unit
limit is the shadow coverage distance, not a world or asset size limit.
Distant shadows currently fade out.
The editor uses the same nine nearest depth comparisons and radial cascade
selection as the runtime. It uses receiver-plane correction for each comparison.
It transforms eye-position derivatives into each cascade's texture coordinates
before comparison, with a zero-gradient fallback for degenerate projections.
Sample centers are clamped to the depth map.
The editor also fades visibility near the fitted map's XY boundary, reducing
hard cutoffs as the projection moves. The fade can soften shadows at the map edge.
Matching editor and player images under motion and qualification of thin geometry, grazing light and
large terrain scenes remain open. No claim of production frame time or
artifact-free rendering follows from the smoke tests.

## Verification

Run `cargo test -p gana_runtime --lib` and
`cargo test -p gana_player` for projection and cache tests.
Run `cargo test -p gana_editor depth_grid_` for conservative depth bounds
and projection reuse across 1,000 camera positions per cascade.
Run `cargo run -p gana_runtime --example gl_draw_smoke` on Windows with
OpenGL 3.3 or newer for atlas tile selection and the existing material
readback checks. The exported player package smoke test also exercises the
runtime shadow cache and virtual texture path.

The local Windows GPU smoke and exported player package smoke passed.
The editor shadow path now samples base-color alpha for ordinary meshes,
terrain tiles and HLOD proxies as well as vegetation. Instanced draws retain
material overrides and submit each material run. Blended runs are discarded
individually by the depth shader. The GPU smoke checks single and instanced
cutouts and blended opacity, including a mixed-material mesh.
The runtime also filters blended material ranges before submitting depth draws
and avoids preparing their base textures for the shadow pass. Opaque overrides
retain the source texture bindings. GPU depth readback checks mixed materials
and overrides, including the number of submitted draw calls.
The editor GPU smoke also compares five shadow configurations against the
runtime using a sloped receiver and distinct synthetic cascade depth maps.
It checks linear HDR pixels, transition ranges, map borders and a single-map
fallback. The fixture checks for both lit and shadowed samples. The test
invalidates editor texture bindings when switching between renderers.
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

The Windows player integration test
`cargo test -p gana_player --release player_refreshes_only_changed_shadow_tiles -- --ignored --nocapture`
verified selective redraw and full invalidation after a caster edit. On a
120-frame synthetic camera path, it drew 7 near tiles, 3 middle tiles and
no far tiles. Refreshing the full atlas on the same dirty frames would
submit 30 tiles. The synchronized run took 0.596 ms on the local RTX 4070.
The fixture uses a small terrain scene and does not establish a production
speedup. The GPU smoke also checks retained tiles, scissor restoration and
failed submissions.
