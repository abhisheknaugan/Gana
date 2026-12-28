# Scene and terrain scale

## Scope

The inline scene codec and scene bundle manifest no longer enforce the historical
32 MiB aggregate limit or the 100,000-object ceiling. Bundle terrain count and
aggregate terrain sample budgets no longer reject a scene. Scene readers used by
the editor, runtime and command-line tools share the same loading path. Bundle
files still have content validation and individual mesh documents retain a
separate 256 MiB guard.

Binary PGM heightmaps can exceed the previous 4,097-sample axis bound. Tiling and
export check integer overflow and report allocation failure where buffers are
explicitly reserved. PNG decoding retains its existing dimension and byte budgets.
The seam tools still limit the selection in one operation to 256 objects.

## Evidence

On Windows, `cargo test --workspace --offline` passed. The explicitly run
`cargo test -p gana_core scene_exceeds_legacy_byte_and_object_thresholds --offline -- --ignored --nocapture`
passed a synthetic scene round trip with more than 100,000 objects and more than
32 MiB of serialized data in 3.19 seconds for the test. This is a debug build with
incremental compilation and debug symbols disabled. It is a functional result,
not a production throughput or memory benchmark.

The workspace suite also exercises more than 256 terrain assets, protected
terrain references during seam edits, weather bundle loading and a 4,101 by 2
PGM import and export. Scene reading supports cooperative cancellation.

## Remaining work

Scene decoding and encoding still materialize complete documents and scene data
in memory. Terrain import builds its tiles in memory. A genuinely large-world
workflow needs incremental authoring, partitioned storage, residency budgets,
streaming and pressure tests on representative hardware. Other asset formats,
subsystem documents and device resources have their own limits. No claim of
unbounded resources or photorealistic rendering follows from these tests.
