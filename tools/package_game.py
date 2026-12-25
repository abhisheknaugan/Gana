"""Package a built executable and explicit assets into a reproducible ZIP."""
import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import stat
import unicodedata
import zipfile

MAX_FILE = 512 * 1024 * 1024
MAX_TOTAL = 2 * 1024 * 1024 * 1024
MAX_ENTRIES = 100_000
BLOCK = 1024 * 1024
MAX_MANIFEST = 16 * 1024 * 1024
WINDOWS_NAMES = {"con", "prn", "aux", "nul", "conin$", "conout$"} | {
    f"{prefix}{n}" for prefix in ("com", "lpt") for n in (*range(1, 10), "¹", "²", "³")
}


def safe_name(name: str) -> str:
    path = PurePosixPath(name)
    parts = name.split("/")
    if (not name or "\\" in name or path.is_absolute() or ":" in name
            or any(ord(c) < 32 or c in '<>"|?*' for c in name)
            or any(p in ("", ".", "..") or p.endswith((" ", "."))
                   or p.split(".")[0].rstrip(" ").lower() in WINDOWS_NAMES for p in parts)):
        raise ValueError(f"Invalid package path: {name}")
    return path.as_posix()



def validate_path_set(names: list[str]) -> None:
    def portable_key(name):
        return unicodedata.normalize("NFC", name).casefold()

    folded = {portable_key(name) for name in names}
    if len(folded) != len(names):
        raise ValueError("Duplicate package path")
    spellings = {}
    for original in names:
        parts = original.split("/")
        for i in range(1, len(parts) + 1):
            prefix = "/".join(parts[:i])
            key = portable_key(prefix)
            if key in spellings and spellings[key] != prefix:
                raise ValueError("Inconsistent package path casing")
            spellings[key] = prefix
    for name in folded:
        parts = name.split("/")
        if any("/".join(parts[:i]) in folded for i in range(1, len(parts))):
            raise ValueError("Package file conflicts with a directory")


def valid_platform(value: object) -> bool:
    return (isinstance(value, str) and 0 < len(value) <= 64
            and value == value.strip() and all(32 <= ord(c) < 127 for c in value))


def unique_object(pairs: list) -> dict:
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("Duplicate manifest key")
        result[key] = value
    return result


def package(executable: Path, assets: Path | None, output: Path, platform: str,
            scene: Path | None = None) -> None:
    if not executable.is_file() or executable.is_symlink() or not valid_platform(platform):
        raise ValueError("A regular executable and platform are required")
    if scene is not None and (not scene.is_file() or scene.is_symlink()):
        raise ValueError("Scene must be a regular file")
    binary_name = ("gana_player" + executable.suffix) if scene else executable.name
    files = [(safe_name("bin/" + binary_name), executable, True)]
    if scene:
        files.append(("assets/main.gana-scene", scene, False))
    if assets is not None:
        if not assets.is_dir() or assets.is_symlink():
            raise ValueError("Assets must be a regular directory")
        for path in sorted(assets.rglob("*")):
            if path.is_symlink():
                raise ValueError("Symlinks are not supported")
            if path.is_file():
                files.append((safe_name("assets/" + path.relative_to(assets).as_posix()), path, False))
                if len(files) > MAX_ENTRIES:
                    raise ValueError("Too many package entries")
    if len(files) > MAX_ENTRIES or len({name.casefold() for name, _, _ in files}) != len(files):
        raise ValueError("Duplicate package path")
    validate_path_set([name for name, _, _ in files])
    sizes = [path.stat().st_size for _, path, _ in files]
    if any(size > MAX_FILE for size in sizes) or sum(sizes) > MAX_TOTAL:
        raise ValueError("Package exceeds size limit")
    manifest = {"format": 1, "platform": platform, "files": {}}
    if scene:
        manifest["entrypoint"] = "bin/" + binary_name
        manifest["scene"] = "assets/main.gana-scene"
    # Exclusive creation protects existing packages from accidental replacement.
    stream = output.open("xb")
    try:
        with stream:
            with zipfile.ZipFile(stream, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=6) as archive:
                total = 0
                for name, path, executable_bit in files:
                    info = zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0))
                    info.compress_type = zipfile.ZIP_DEFLATED
                    info.external_attr = (stat.S_IFREG | (0o755 if executable_bit else 0o644)) << 16
                    digest, size = hashlib.sha256(), 0
                    with path.open("rb") as source, archive.open(info, "w") as target:
                        while block := source.read(BLOCK):
                            size += len(block)
                            total += len(block)
                            if size > MAX_FILE or total > MAX_TOTAL:
                                raise ValueError("File grew beyond package limit")
                            digest.update(block)
                            target.write(block)
                    manifest["files"][name] = {"sha256": digest.hexdigest(), "size": size}
                info = zipfile.ZipInfo("manifest.json", (1980, 1, 1, 0, 0, 0))
                info.compress_type = zipfile.ZIP_DEFLATED
                encoded = json.dumps(manifest, sort_keys=True, separators=(",", ":")).encode()
                if len(encoded) > MAX_MANIFEST:
                    raise ValueError("Package manifest exceeds limit")
                archive.writestr(info, encoded)
    except Exception:
        output.unlink(missing_ok=True)
        raise


def verify(path: Path) -> dict:
    with zipfile.ZipFile(path) as archive:
        infos = archive.infolist()
        names = [safe_name(i.orig_filename) for i in infos]
        if (len(names) > MAX_ENTRIES + 1 or len(names) != len({n.casefold() for n in names})
                or "manifest.json" not in names):
            raise ValueError("Invalid package entries")
        validate_path_set(names)
        if any(i.is_dir() or i.flag_bits & 1 or stat.S_IFMT(i.external_attr >> 16) not in (0, stat.S_IFREG) for i in infos):
            raise ValueError("Only unencrypted regular files are supported")
        if (any(i.file_size > MAX_FILE for i in infos)
                or sum(i.file_size for i in infos if i.filename != "manifest.json") > MAX_TOTAL):
            raise ValueError("Package exceeds size limit")
        if archive.getinfo("manifest.json").file_size > MAX_MANIFEST:
            raise ValueError("Package manifest exceeds limit")
        manifest = json.loads(archive.read("manifest.json"), object_pairs_hook=unique_object)
        if (not isinstance(manifest, dict) or type(manifest.get("format")) is not int
                or manifest["format"] != 1 or not valid_platform(manifest.get("platform"))
                or not isinstance(manifest.get("files"), dict)
                or set(manifest["files"]) != set(names) - {"manifest.json"}):
            raise ValueError("Invalid package manifest")
        files = manifest["files"]
        binaries = [name for name in files if name.startswith("bin/")]
        if (len(binaries) != 1 or len(binaries[0].split("/")) != 2
                or any(not name.startswith(("bin/", "assets/")) for name in files)):
            raise ValueError("Invalid package layout")
        if "entrypoint" in manifest or "scene" in manifest:
            if (not isinstance(manifest.get("entrypoint"), str)
                    or manifest["entrypoint"] != binaries[0]
                    or manifest["entrypoint"] not in manifest["files"]
                    or manifest.get("scene") != "assets/main.gana-scene"
                    or manifest["scene"] not in manifest["files"]):
                raise ValueError("Invalid player entrypoint")
        for name, entry in manifest["files"].items():
            if (not isinstance(entry, dict) or type(entry.get("size")) is not int
                    or entry["size"] < 0 or not isinstance(entry.get("sha256"), str)
                    or len(entry["sha256"]) != 64
                    or any(c not in "0123456789abcdef" for c in entry["sha256"])):
                raise ValueError("Invalid package file record")
            digest, size = hashlib.sha256(), 0
            with archive.open(name) as source:
                while block := source.read(BLOCK):
                    size += len(block)
                    digest.update(block)
            if size != entry["size"] or digest.hexdigest() != entry["sha256"]:
                raise ValueError(f"Package checksum mismatch: {name}")

    return manifest



def unpack_package(path: Path, destination: Path) -> None:
    """Extract a verified package into a new directory without executing it."""
    with path.open("rb") as stream:
        manifest = verify(stream)
        stream.seek(0)
        with zipfile.ZipFile(stream) as archive:
            destination.mkdir(exist_ok=False)
            files, directories = [], []
            try:
                for name in archive.namelist():
                    target = destination.joinpath(*name.split("/"))
                    missing = []
                    parent = target.parent
                    while parent != destination and not parent.exists():
                        missing.append(parent)
                        parent = parent.parent
                    for directory in reversed(missing):
                        directory.mkdir()
                        directories.append(directory)
                    with target.open("xb") as output:
                        files.append(target)
                        digest, size = hashlib.sha256(), 0
                        with archive.open(name) as source:
                            while block := source.read(BLOCK):
                                size += len(block)
                                if size > MAX_FILE:
                                    raise ValueError("Extracted file exceeds size limit")
                                digest.update(block)
                                output.write(block)
                        if name != "manifest.json":
                            record = manifest["files"][name]
                            if size != record["size"] or digest.hexdigest() != record["sha256"]:
                                raise ValueError("Extracted file checksum mismatch")
                    # Restore only the package's single binary as executable.
                    # Never copy arbitrary archive permission or special bits.
                    if os.name == "posix" and name.startswith("bin/"):
                        target.chmod(0o755)
            except Exception:
                for file in reversed(files):
                    file.unlink(missing_ok=True)
                for directory in reversed(directories):
                    directory.rmdir()
                destination.rmdir()
                raise


def inspect_package(path: Path) -> dict:
    """Return verified package metadata without extracting or running anything."""
    manifest = verify(path)
    files = manifest["files"]
    return {
        "format": manifest["format"],
        "platform": manifest["platform"],
        "file_count": len(files),
        "total_bytes": sum(entry["size"] for entry in files.values()),
        "entrypoint": manifest.get("entrypoint"),
        "scene": manifest.get("scene"),
        "files": files,
    }



def compare_packages(before: Path, after: Path) -> dict:
    """Compare verified file records and release metadata."""
    old, new = verify(before), verify(after)
    a, b = old["files"], new["files"]
    return {
        "added": sorted(b.keys() - a.keys()),
        "removed": sorted(a.keys() - b.keys()),
        "changed": sorted(name for name in a.keys() & b.keys() if a[name] != b[name]),
        "metadata_changed": {
            key: {"before": old.get(key), "after": new.get(key)}
            for key in ("platform", "entrypoint", "scene") if old.get(key) != new.get(key)
        },
    }


def archive_sha256(path: Path) -> str:
    """Hash the complete ZIP bytes in bounded chunks."""
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        while block := stream.read(BLOCK):
            digest.update(block)
    return digest.hexdigest()


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    build = commands.add_parser("build")
    build.add_argument("executable", type=Path)
    build.add_argument("output", type=Path)
    build.add_argument("--assets", type=Path)
    build.add_argument("--scene", type=Path)
    build.add_argument("--platform", required=True)
    check = commands.add_parser("verify")
    check.add_argument("package", type=Path)
    inspect = commands.add_parser("inspect")
    inspect.add_argument("package", type=Path)
    unpack = commands.add_parser("unpack")
    unpack.add_argument("package", type=Path)
    unpack.add_argument("destination", type=Path)
    diff = commands.add_parser("compare")
    diff.add_argument("before", type=Path)
    diff.add_argument("after", type=Path)
    diff.add_argument("--require-identical", action="store_true",
                      help="Also compare complete ZIP bytes and fail if they differ")
    args = parser.parse_args()
    try:
        if args.command == "build":
            package(args.executable, args.assets, args.output, args.platform, args.scene)
        elif args.command == "compare":
            result = compare_packages(args.before, args.after)
            if args.require_identical:
                before = archive_sha256(args.before)
                after = archive_sha256(args.after)
                result["archive_sha256"] = {"before": before, "after": after}
                result["archive_identical"] = before == after
            print(json.dumps(result, indent=2, sort_keys=True))
            if args.require_identical and not result["archive_identical"]:
                raise SystemExit(1)
        elif args.command == "unpack":
            unpack_package(args.package, args.destination)
        elif args.command == "inspect":
            print(json.dumps(inspect_package(args.package), indent=2, sort_keys=True))
        else:
            verify(args.package)
    except (ValueError, OSError, KeyError, zipfile.BadZipFile) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
