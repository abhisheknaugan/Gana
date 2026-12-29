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
lines. The decoded overrides remain resident, and older-version migrations and
layered checkpoints still materialize documents. Large-scale IO and crash-recovery
qualification remain open.
