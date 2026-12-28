# Skeletal animation scale

Skeletal clips and event documents no longer impose fixed document byte,
aggregate key or event count ceilings. Bound character takes and editor file
reads follow the expanded skeletal path. Track validation, skeleton binding,
finite values and event timing checks remain in place. Morph documents retain
their separate limits.

The synthetic `dense_animation_exceeds_legacy_key_and_event_limits` test
round-trips 250,001 keys and 65,537 events with skeleton binding, then tests
the standalone event document. Run it with
`cargo test -p gana_core dense_animation_exceeds_legacy_key_and_event_limits --offline -- --ignored`.
Windows workspace tests and strict Clippy passed.

Documents and keys are still materialized in memory. Streaming animation,
compressed tracks and real-time profiling of dense playback remain open.
