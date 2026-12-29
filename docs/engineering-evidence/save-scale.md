# Persistent save scale

Local saves no longer reject payloads at 16 MiB. Existing GSAV records remain
readable and writable for lengths representable by 32 bits. GS64 extends the
length field to 64 bits. Both formats validate the declared length, file size,
version and CRC before a load succeeds. Recovery and atomic replacement remain
in place.

Catalog verification reads checksums in 64 KiB chunks without retaining save
payloads. The default catalog has no fixed slot, directory-entry or total-byte
ceiling. Callers can still set an explicit verification budget. Game session
and migration paths no longer enforce the old payload ceiling.

Tests cover a save larger than 16 MiB, backup preservation, catalog budgets and
extended header recovery. Backup copies stream to a temporary file and are
verified before replacement. `save_from_reader` and `save_with_writer` stage
GS64 payloads with incremental checksums and rotate the backup only after the
new payload is flushed. `load_to_writer` validates before emitting data and
can recover from a corrupt primary. Output errors may leave partial output.

Current-version world change saves and loads stream records through these paths.
World changes, patches and layer stacks no longer have aggregate byte or count
ceilings. Individual world-change records are limited to 4 KiB to reject malformed
lines. Layer and patch files also stream their sections. Layered slot saves
count encoded bytes for the existing section lengths, then stream the sections
into the atomic slot. The player decodes layers directly from the verified slot
and checks their resolved overrides against the play checkpoint before installation.
Play saves stream world overrides into the checkpoint without building a complete
game or play document. Origin-aware and layered saves use the same writer.
Current-version play restoration decodes world overrides directly from bounded
slot sections. The player prepares layers and play state before installing either.
Other play sections are still materialized individually, and decoded overrides
remain resident. Tests cover byte compatibility, section lengths, 300 layers,
100,001 world changes, small read buffers, unlayered payloads, truncated sections
and trailing data. Older-version migrations and the compatibility API that returns
raw play bytes still materialize documents. Large-scale IO and crash-recovery
qualification remain open.

The release-mode synthetic patch benchmark on an AMD Ryzen 9 7900X with
Rust 1.100.1 serialized 100,000 records to 3,788,970 bytes. One run measured
27.0 ms for a materialized string and 24.5 ms for streaming to a sink. This
measures serialization only and does not establish disk throughput or peak RAM.

```powershell
cargo test --release -p gana_runtime world_patch_streaming_benchmark --lib -- --ignored --nocapture
```

On the same CPU and compiler, a single release-mode run decoded 100,000 game
records in 54.7 ms after reading the file into a string and 48.9 ms through a
buffered file reader. The fixture was just written and may be cached. This
measures game-section decoding, excluding slot checksum verification and peak RAM.

```powershell
cargo test --release -p gana_runtime game_payload_streaming_read_benchmark --lib -- --ignored --nocapture
```
