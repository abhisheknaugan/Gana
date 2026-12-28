# glTF buffer scale

External glTF buffers and GLB binary chunks no longer have a fixed aggregate
128 MiB import ceiling. Dependency inspection and cached import snapshots use
the same buffer path. Static OBJ and glTF section output no longer imposes a
100,000-section ceiling. Relative path containment and buffer range validation
remain enforced.

The ignored `external_gltf_buffer_exceeds_legacy_aggregate_limit` test imports
a synthetic external buffer larger than 128 MiB, checks cache build and hit,
and compares the snapshot and source fingerprint. Run it with
`cargo test -p gana_assets external_gltf_buffer_exceeds_legacy_aggregate_limit --offline -- --ignored`.

Buffers and snapshots still reside in memory. JSON, embedded images, sparse
accessors and individual mesh sections retain separate bounds. Large source
geometry can still hit importer-specific limits. This work does not establish
production memory usage or streaming throughput.
