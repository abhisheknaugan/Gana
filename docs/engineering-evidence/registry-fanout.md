# Asset dependency fanout

The registry now accepts dependency sets beyond the former 4,096 IDs per asset.
Its reader grows records in chunks with fallible reservation. Paths retain their
portable length validation. Duplicate IDs, missing references and cycles remain
invalid. The reverse index continues to serve affected-asset queries.

The regression test `large_dependency_fanout_round_trips` builds a 5,000-edge
asset, saves and decodes it, queries its reverse dependencies and rejects a
cycle. Registry records and graph indexes still reside in memory. Large graph
editing, disk-backed traversal and memory pressure require further qualification.
