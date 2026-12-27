"""Read-only integrity and size audit for Gana scene bundles."""
from dataclasses import dataclass
import math
from pathlib import Path
import re
import stat

MAX_MANIFEST_BYTES = 32 * 1024 * 1024
MAX_DOCUMENT_BYTES = 8 * 1024 * 1024
MAX_TERRAIN_BYTES = 512 * 1024 * 1024
MAX_SAMPLES = 4 * 1024 * 1024
MAX_TERRAINS = 256
U64_MAX = (1 << 64) - 1
DOCUMENT_NAME = re.compile(r"terrain-(0|[1-9][0-9]{0,19})-(0|[1-9][0-9]{0,19})\.gana-terrain\Z")


@dataclass(frozen=True)
class TerrainEntry:
    mesh: int
    fingerprint: int
    width: int
    depth: int
    spacing: float
    size: int

    @property
    def filename(self):
        return f"terrain-{self.mesh}-{self.fingerprint}.gana-terrain"


@dataclass(frozen=True)
class BundleAudit:
    manifest_bytes: int
    manifest_fingerprint: int
    terrains: tuple
    retained_documents: int
    retained_bytes: int
    other_entries: int


def unsigned(value):
    if not re.fullmatch(r"[0-9]{1,20}", value):
        raise ValueError("Invalid unsigned integer")
    number = int(value)
    if number > U64_MAX:
        raise ValueError("Integer exceeds u64")
    return number


def fingerprint(data):
    value = 0xCBF29CE484222325
    for byte in data:
        value = ((value ^ byte) * 0x100000001B3) & U64_MAX
    return value


def read_regular(path, limit):
    info = path.lstat()
    if (not stat.S_ISREG(info.st_mode)
            or getattr(info, "st_file_attributes", 0) & getattr(stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0)
            or info.st_size > limit):
        raise ValueError(f"Invalid or oversized file: {path.name}")
    with path.open("rb") as stream:
        data = stream.read(limit + 1)
    if len(data) > limit:
        raise ValueError(f"File exceeds size limit: {path.name}")
    return data


def references(manifest):
    lines = manifest.decode("utf-8").splitlines()
    if not lines or lines[0] not in {"gana-scene 54", "gana-scene 56", "gana-scene 58", "gana-scene 60"}:
        raise ValueError("Expected a supported scene bundle version")
    refs = {}
    for line in lines[1:]:
        if not line.startswith("terrain-external"):
            continue
        fields = line.split()
        if len(fields) != 3 or fields[0] != "terrain-external":
            raise ValueError("Invalid external terrain reference")
        mesh, digest = map(unsigned, fields[1:])
        if mesh in refs or len(refs) >= MAX_TERRAINS:
            raise ValueError("Duplicate or excessive terrain references")
        refs[mesh] = digest
    return refs


def inspect_document(data, mesh, digest):
    if fingerprint(data) != digest:
        raise ValueError(f"Terrain fingerprint mismatch for mesh {mesh}")
    lines = data.decode("utf-8").splitlines()
    if len(lines) != 2 or lines[0] != "gana-terrain 1":
        raise ValueError(f"Invalid terrain document for mesh {mesh}")
    fields = lines[1].split(maxsplit=5)
    if len(fields) != 6 or fields[0] != "terrain" or unsigned(fields[1]) != mesh:
        raise ValueError(f"Terrain identity mismatch for mesh {mesh}")
    width, depth = map(unsigned, fields[2:4])
    spacing = float(fields[4])
    if not (2 <= width <= 257 and 2 <= depth <= 257 and math.isfinite(spacing)
            and 0.01 <= spacing < 1000):
        raise ValueError(f"Invalid terrain dimensions for mesh {mesh}")
    return TerrainEntry(mesh, digest, width, depth, spacing, len(data))


def audit_bundle(directory):
    directory = Path(directory)
    manifest = read_regular(directory / "scene.gana-scene", MAX_MANIFEST_BYTES)
    refs = references(manifest)
    entries = []
    total_bytes = total_samples = 0
    for mesh, digest in refs.items():
        name = f"terrain-{mesh}-{digest}.gana-terrain"
        data = read_regular(directory / name, MAX_DOCUMENT_BYTES)
        entry = inspect_document(data, mesh, digest)
        total_bytes += entry.size
        total_samples += entry.width * entry.depth
        if total_bytes > MAX_TERRAIN_BYTES or total_samples > MAX_SAMPLES:
            raise ValueError("Terrain bundle exceeds its budget")
        entries.append(entry)
    active = {entry.filename for entry in entries}
    retained = retained_bytes = other = 0
    for path in directory.iterdir():
        if path.name == "scene.gana-scene" or path.name in active:
            continue
        match = DOCUMENT_NAME.fullmatch(path.name)
        info = path.lstat()
        regular = (stat.S_ISREG(info.st_mode)
                   and not getattr(info, "st_file_attributes", 0) & getattr(stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0))
        if match and regular and all(int(n) <= U64_MAX for n in match.groups()):
            retained += 1
            retained_bytes += info.st_size
        else:
            other += 1
    return BundleAudit(len(manifest), fingerprint(manifest), tuple(entries), retained, retained_bytes, other)
