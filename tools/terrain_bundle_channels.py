"""Validate encoded channels of active terrain documents without editing them."""
from pathlib import Path

from terrain_bundle_audit import MAX_DOCUMENT_BYTES, audit_bundle, inspect_document, read_regular
from terrain_bundle_layers import layer_signature
from terrain_bundle_seams import decode_heights, decode_paint


def validate_channels(directory, audit=None):
    directory = Path(directory)
    audit = audit if audit is not None else audit_bundle(directory)
    samples = 0
    for entry in audit.terrains:
        try:
            data = read_regular(directory / entry.filename, MAX_DOCUMENT_BYTES)
            inspect_document(data, entry.mesh, entry.fingerprint)
            decode_heights(data, entry)
            decode_paint(data, entry)
            layer_signature(data)
        except (ValueError, OverflowError, UnicodeError) as error:
            raise ValueError(f"Invalid channels for terrain {entry.mesh}: {error}") from error
        samples += entry.width * entry.depth
    return {"documents": len(audit.terrains), "samples": samples}
