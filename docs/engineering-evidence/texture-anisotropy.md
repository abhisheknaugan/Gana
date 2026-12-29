# Material texture anisotropy

The editor and runtime request up to 8x anisotropy for ordinary material
textures. The runtime also applies the request to individually streamed mips.
The complete-chain device accepts an explicit request through
`new_with_anisotropy`. A request of zero or one leaves isotropic filtering
in place.

The first texture probes the current context. An unsupported enum disables
further attempts for that device. Other GL errors are reported. The driver
may clamp the request to its supported maximum. Virtual texture atlases use
explicit cross-page filtering. Shadow maps, render targets and UI glyph textures
retain their existing filters.
See the [Khronos extension specification](https://registry.khronos.org/OpenGL/extensions/EXT/EXT_texture_filter_anisotropic.txt).

## Verification

Run `cargo test -p gana_runtime gl_anisotropy` for capability probing and
fallback tests. Run the editor with `--runtime-tone-map-smoke-test` on Windows
to check texture parameters and the GPU stripe fixture.

On the local RTX 4070 with driver 621.14, the grazing fixture measured red
channel contrast of 0.0 with isotropic filtering and 0.5 with anisotropy.
The fixture uses a synthetic 64 by 64 stripe texture and an eight-to-one
texture footprint. This result does not establish performance or quality on
representative terrain, across motion, or for virtual textures. Measure those
workloads before qualification under X02.

## Virtual textures

The shared material and directional depth shaders estimate the principal axes
of the UV footprint and use up to four trilinear taps along its major axis.
Each bilinear tap resolves its own page table entry, including across atlas
slots and wrapped UV boundaries. The request planner uses the same fourfold
footprint ratio and pads page bounds for the filter. Existing residency budgets
still apply.

The editor GPU smoke test includes a grazing stripe fixture with shuffled
atlas pages. The fixture checks the sampled pixels against the expected
stripes. It does not establish real-world performance or streaming quality.
The planner computes perspective-correct UV derivatives at triangle vertices
and centers, then chooses the finest estimated mip per mesh and texture.
It processes at most 8192 triangles per planning pass. Incomplete projections,
missing UVs and exhausted budgets request the finest mip before residency
coarsening. The sampled derivatives approximate the footprint across a triangle.
Representative scenes and camera motion remain part of X02.

The release planning benchmark measured a median of 473 microseconds and a
95th percentile of 542 microseconds for 32 textures and 1024 single-triangle
instances over 100 frames on the local machine. Run the ignored
`projected_virtual_requests_scale_benchmark` test in release mode to repeat it.
Complex meshes and representative production scenes require separate measurements.

## Moving GPU traversal

The ignored player tests `moving_virtual_texture_profile_gpu` and
`grazing_virtual_texture_profile_gpu` traverse 64 panels for 180 frames each.
The grazing case uses horizontal panels and sheared UVs. Run the tests serially
in release mode on an interactive Windows OpenGL session.

On the local RTX 4070, the grazing run recorded 180 GPU samples, 85 uploads,
25 evictions, 0.199 ms preparation p95, 3.13 ms GPU p95 and 4.78 ms wall p95.
The upright run recorded 62 uploads, 2 evictions, 0.146 ms preparation p95
and 1.63 ms GPU p95. Both reached a global mip bias of 3 under pressure.
Timings and upload counts vary with scheduling and driver behavior.

The scene planner replaces pending requests each frame and protects the
resident visible working set. Obsolete queued reads are skipped, and results
from reads already in progress are discarded. Source reads already executing
cannot be interrupted. The synthetic traversal does not establish quality
or performance for production terrain.
