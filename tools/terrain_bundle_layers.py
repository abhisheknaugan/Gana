"""Read terrain layer definitions for offline paint compatibility checks."""
import hashlib

from terrain_bundle_audit import unsigned

TAGS = ("layers", "normal-layers", "roughness-layers")


def layer_signature(data):
    """Return slot-ordered map identities and tiling, independent of record order."""
    lines = data.decode("utf-8").splitlines()
    if len(lines) != 2:
        raise ValueError("Invalid terrain document")
    fields = lines[1].split()
    if len(fields) < 6 or fields[0] != "terrain":
        raise ValueError("Invalid terrain record")
    index = 7 if fields[5] == "rle" else 6

    def take():
        nonlocal index
        if index >= len(fields):
            raise ValueError("Incomplete terrain layer record")
        value = fields[index]
        index += 1
        return value

    if index < len(fields) and fields[index] in ("paint", "paint-rle"):
        take()
        take()
    tiling = 4
    if index < len(fields) and fields[index] == "tiling":
        take()
        tiling = unsigned(take())
        if not 1 <= tiling <= 16:
            raise ValueError("Invalid terrain layer tiling")
    maps = {}
    while index < len(fields):
        tag = take()
        if tag not in TAGS or tag in maps:
            raise ValueError("Invalid or duplicate terrain layer tag")
        count = unsigned(take())
        if not 1 <= count <= 4:
            raise ValueError("Invalid terrain layer count")
        slots = {}
        for _ in range(count):
            slot, width, height = (unsigned(take()) for _ in range(3))
            encoded = take()
            if (slot >= 4 or slot in slots or not 1 <= width <= 256 or not 1 <= height <= 256
                    or len(encoded) != width * height * 8):
                raise ValueError("Invalid terrain layer dimensions or slot")
            pixels = bytes.fromhex(encoded)
            slots[slot] = (width, height, hashlib.sha256(pixels).hexdigest())
        maps[tag] = tuple(sorted(slots.items()))
    return (tiling if maps else 4, tuple((tag, maps.get(tag, ())) for tag in TAGS))
