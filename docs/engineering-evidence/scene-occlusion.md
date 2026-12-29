# Presented world visibility

The OpenGL presented world path applies conservative CPU occlusion after frustum
and user visibility filtering and before texture requests and draw planning.
Depth-only passes bypass it. The renderer exposes an enable switch and counters
for tested instances, selected occluders, rasterized triangles and culled instances.
The last counters describe the most recent presented world call.

The filter projects mesh bounds and rasterizes actual front-facing triangles
from a bounded set of large opaque objects. A grid cell is usable only when
all its corners lie strictly inside a triangle. The stored depth is the farthest
vertex depth, and candidates must lie behind that depth with a bias across every
covered cell. Bounds crossing the clip planes or viewport edges are retained.
Transparent meshes, water and base-textured occluders are excluded. Mirrored
transforms use the same winding convention as the draw path.

The coarse grid deliberately leaves gaps along triangle edges. Small or thin
occluders and textured surfaces may therefore provide little benefit. Filtering
has CPU and temporary memory costs and is skipped for small instance sets. It
does not replace GPU-driven visibility or indirect submission. Those remain open
under R01. Representative image comparisons, frame timings and GPU qualification
remain necessary before claiming production performance or visual equivalence.

## Verification

Run `cargo test -p gana_runtime scene_occlusion --lib` for focused tests.
Run `cargo test --release -p gana_runtime benchmark_dense_visibility --lib -- --ignored --nocapture`
for the synthetic 100,000-instance CPU benchmark. Its timing includes cloning
the input batches and is not a GPU frame measurement.

On an AMD Ryzen 9 7900X with Rust 1.100.1, the release benchmark averaged
14.64 ms over ten iterations. All 100,000 small instances were behind one
opaque wall. This measures a favorable synthetic arrangement and includes batch
cloning. It does not establish a net frame-time improvement.

The bounds projection now transforms the box origin and three edges once,
then derives clip-space corners. The query bounds are expanded slightly for
rounding. Tests compare 10,000 transformed volumes against the original
corner projection, including perspective and mirrored transforms.

In a later serial run on the same machine, 100,000 volume projections took
7.76 ms with the reference method and 4.51 ms with clip edges. The dense visibility
benchmark measured 8.14 ms including cloning. These are synthetic single-run
measurements and can vary with workload and system load. Run
`cargo test --release -p gana_runtime scene_occlusion::tests::benchmark_projection_methods --lib -- --ignored --nocapture --test-threads=1`
to compare projection methods.
