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
verified before replacement. Loading still materializes the payload in memory.
Incremental world saves and large-scale IO and crash-recovery qualification
remain open.
