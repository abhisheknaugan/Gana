# Terrain streaming admission

The runtime indexes terrain fields by mesh ID once per preparation call. It
measures camera distance to each field's horizontal footprint in local space
before creating a render cache or preparing its surface. The local radius uses
an inverse-transform norm bound, matching the chunk cache's conservative
distance policy for rotated and scaled fields. Resident fields retain the
existing ten percent eviction band.

The shared chunk budget is assigned in footprint-distance order. Large fields
whose edges overlap the camera can receive work before smaller fields with
closer origins. Distant fields release their render caches and can be admitted
again when approached. Automatic seam discovery still considers the complete
scene and is scheduled separately.

Tests cover distant admission, eviction, reentry, mirrored scale, rotation and
budget priority. Run `cargo test -p gana_runtime scene_terrain::tests --lib`.
The ignored `benchmark_distant_terrain_admission` test measures preparation
with 10,000 distant objects and one nearby field. Run it in release mode with
`cargo test --release -p gana_runtime benchmark_distant_terrain_admission --lib -- --ignored --nocapture`.

On a Ryzen 9 7900X with Rust 1.100.1, ten release preparation calls averaged
1.22 ms for 10,000 distant objects sharing one field and one nearby object.
This synthetic test excludes rendering, seam discovery and distinct field data.

This is one part of T01. Hierarchical height data residency, multiresolution
world streaming and representative traversal qualification remain open.
