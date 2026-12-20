"""Package a built executable and explicit assets into a reproducible ZIP."""
import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath
import stat
import zipfile

MAX_FILE = 512 * 1024 * 1024
MAX_TOTAL = 2 * 1024 * 1024 * 1024
MAX_ENTRIES = 100_000
BLOCK = 1024 * 1024


def safe_name(name: str) -> str:
    path = PurePosixPath(name)
    if not name or "\\" in name or path.is_absolute() or any(p in ("", ".", "..") for p in name.split("/")) or ":" in name:
        raise ValueError(f"Invalid package path: {name}")
    return path.as_posix()


def package(executable: Path, assets: Path | None, output: Path, platform: str,
            scene: Path | None = None) -> None:
    if not executable.is_file() or executable.is_symlink() or not platform:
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
    if len(files) > MAX_ENTRIES or len({name for name, _, _ in files}) != len(files):
        raise ValueError("Duplicate package path")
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
                if len(encoded) > 16 * 1024 * 1024:
                    raise ValueError("Package manifest exceeds limit")
                archive.writestr(info, encoded)
    except Exception:
        output.unlink(missing_ok=True)
        raise


def verify(path: Path) -> None:
    with zipfile.ZipFile(path) as archive:
        infos = archive.infolist()
        names = [safe_name(i.filename) for i in infos]
        if len(names) > MAX_ENTRIES + 1 or len(names) != len(set(names)) or "manifest.json" not in names:
            raise ValueError("Invalid package entries")
        if any(i.file_size > MAX_FILE for i in infos) or sum(i.file_size for i in infos) > MAX_TOTAL:
            raise ValueError("Package exceeds size limit")
        if archive.getinfo("manifest.json").file_size > 16 * 1024 * 1024:
            raise ValueError("Package manifest exceeds limit")
        manifest = json.loads(archive.read("manifest.json"))
        if manifest.get("format") != 1 or set(manifest.get("files", {})) != set(names) - {"manifest.json"}:
            raise ValueError("Invalid package manifest")
        if "entrypoint" in manifest or "scene" in manifest:
            if (manifest.get("entrypoint") not in manifest["files"]
                    or manifest.get("scene") != "assets/main.gana-scene"
                    or manifest["scene"] not in manifest["files"]):
                raise ValueError("Invalid player entrypoint")
        for name, entry in manifest["files"].items():
            digest, size = hashlib.sha256(), 0
            with archive.open(name) as source:
                while block := source.read(BLOCK):
                    size += len(block)
                    digest.update(block)
            if size != entry["size"] or digest.hexdigest() != entry["sha256"]:
                raise ValueError(f"Package checksum mismatch: {name}")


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
    args = parser.parse_args()
    try:
        if args.command == "build":
            package(args.executable, args.assets, args.output, args.platform, args.scene)
        else:
            verify(args.package)
    except (ValueError, OSError, KeyError, zipfile.BadZipFile) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
