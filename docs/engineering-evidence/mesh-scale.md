# Mesh import scale

Static meshes and scene mesh records no longer impose the 200,000 vertex and
300,000 triangle section targets as hard limits. Vertex indices remain 32-bit.
glTF accessors and OBJ source geometry can exceed the former importer ceilings.
Sectioned imports retain their smaller targets for independently usable assets.
Morph targets and character geometry follow the expanded vertex range.

glTF JSON and embedded buffer size ceilings were removed. JSON nesting checks,
index validation, checked size arithmetic and path containment remain. The mesh
cache reader validates counts against remaining bytes. Cache product size is
still limited, so large products may require a cache bypass.

The workspace suite and explicit large glTF and mesh serialization stress tests
exercise the new paths. Geometry, source documents and sparse accessors still
materialize in memory. Streaming geometry, texture scale, GPU upload limits and
large-scene frame-time qualification remain open.
