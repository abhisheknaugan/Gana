# Model importer registry

`ModelImporter` provides format-specific conversion, dependency inspection,
compatibility diagnostics and optional section import. Register an implementation
with `register_model_importer` before opening the editor or scanning content.
Extensions must be lowercase ASCII without a dot. Existing model, texture and
audio extensions cannot be replaced. Registration is process-local and atomic.
An independent `ModelImporterRegistry` is available for tools that need their
own dispatch table.

The editor model picker and content scanner use registered extensions.
Dependency inspection supplies source-relative URIs and fingerprints. The
`inspect_model_file_dependency` helper resolves contained files and hashes them
in a stream. Custom model fingerprints include importer ID and version, source
contents and dependency fingerprints. Snapshot import checks the fingerprint
again before returning. Section snapshots and dependency indexing use the same
dispatch. Change the importer version when conversion behavior changes.

Tests register a fixture format, discover and index it, import and fingerprint it,
change a dependency, and reject a source changed during conversion. The built-in
glTF and OBJ importers retain their specialized cache implementations.

Custom importers are Rust implementations linked into the process. Dynamic plugin
loading, a custom persistent product cache and format-specific editor controls
remain open. Importers must accurately enumerate their dependencies and return
actionable errors for malformed input.
