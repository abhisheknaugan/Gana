# Release package checks

Build a package with `tools/package_game.py`, then check it against a project-owned
JSON policy. The checker verifies the ZIP layout and file hashes before applying
the policy. It does not run the executable or establish that a game plays correctly.

```powershell
python tools/package_game.py build player.exe candidate.zip --scene main.gana-scene --assets game-assets --platform windows
python tools/check_release_package.py candidate.zip release-policy.json
python tools/check_release_package.py candidate.zip release-policy.json --baseline previous.zip --explain-growth
```

The following is an example policy. Set budgets from measured releases and the
project's target hardware and distribution requirements.

```json
{
  "format": 1,
  "platform": "windows",
  "require_player": true,
  "max_total_bytes": 1073741824,
  "max_file_bytes": 268435456,
  "max_file_count": 20000,
  "max_growth_bytes": 52428800,
  "required_files": ["assets/main.gana-scene"],
  "forbidden_dirs": ["assets/source"]
}
```

All fields except `format` and `platform` are optional. `max_growth_bytes`
requires a verified baseline for the same platform and uses uncompressed payload
sizes. `--explain-growth` lists files with changed sizes, including additions
and removals. `required_sha256` can map package paths to lowercase SHA-256
digests for critical assets. Paths use forward slashes and are case sensitive.

Exit codes are 0 for a passing policy, 1 for policy violations, and 2 for invalid
input or an unreadable package. Successful checks and policy violations produce
JSON on standard output. Run the exported game on a clean target machine and
record gameplay, loading, and performance results separately before release.
