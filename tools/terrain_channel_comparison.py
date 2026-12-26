"""Compare decoded channels of revised terrain documents in two bundles."""
from pathlib import Path

from terrain_bundle_audit import MAX_DOCUMENT_BYTES, audit_bundle, inspect_document, read_regular
from terrain_bundle_layers import layer_signature
from terrain_bundle_seams import decode_heights, decode_paint


def compare_channels(before, after):
    roots = (Path(before), Path(after))
    audits = tuple(audit_bundle(root) for root in roots)
    maps = tuple({entry.mesh: entry for entry in audit.terrains} for audit in audits)
    old, new = maps
    results = []

    def channels(root, entry):
        data = read_regular(root / entry.filename, MAX_DOCUMENT_BYTES)
        inspect_document(data, entry.mesh, entry.fingerprint)
        return decode_heights(data, entry), decode_paint(data, entry), layer_signature(data)

    for mesh in sorted(old.keys() & new.keys()):
        a, b = old[mesh], new[mesh]
        if a.fingerprint == b.fingerprint:
            continue
        ah, ap, al = channels(roots[0], a)
        bh, bp, bl = channels(roots[1], b)
        same_grid = (a.width, a.depth, a.spacing) == (b.width, b.depth, b.spacing)
        entry = {"mesh": mesh, "grid_changed": not same_grid, "layers_changed": al != bl,
                 "before_grid": [a.width, a.depth, a.spacing],
                 "after_grid": [b.width, b.depth, b.spacing],
                 "height_samples_changed": None, "max_height_delta": None,
                 "paint_samples_changed": None}
        if same_grid:
            entry["height_samples_changed"] = sum(x != y for x, y in zip(ah, bh))
            entry["max_height_delta"] = max((abs(x - y) for x, y in zip(ah, bh)), default=0.0)
            entry["paint_samples_changed"] = sum(ap[i:i + 4] != bp[i:i + 4] for i in range(0, len(ap), 4))
        results.append(entry)
    return {"added_meshes": sorted(new.keys() - old.keys()), "removed_meshes": sorted(old.keys() - new.keys()),
            "revised": results}
