# Release package checks

These checks contribute to the shipping gate in the [version-one scope](v1-scope.md). A passing archive check alone does not qualify a release.

Build a package with `tools/package_game.py`, then check it against a project-owned
JSON policy. The checker verifies the ZIP layout and file hashes before applying
the policy. It does not run the executable or establish that a game plays correctly.

```powershell
python tools/package_game.py build player.exe candidate.zip --scene main.gana-scene --assets game-assets --platform windows
python tools/check_release_package.py candidate.zip release-policy.json
python tools/check_release_package.py candidate.zip release-policy.json --baseline previous.zip --explain-growth
python tools/check_release_package.py candidate.zip release-policy.json --baseline previous.zip --explain-changes
python tools/package_game.py compare first-build.zip second-build.zip --require-identical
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
digests for critical assets. Paths use forward slashes. Required files and hashes
use exact spelling. Forbidden directories are matched without case distinctions
and with Unicode normalization for portability.

`--explain-changes` compares verified file hashes and reports added, removed
and modified paths. It also detects edits that leave file sizes unchanged.
Both comparison options require a baseline for the same platform.
An optional `max_changed_files` budget requires a baseline and counts
added, removed and modified paths by hash. Zero permits identical payloads
only. A rename counts as one removal and one addition.
`max_changed_payload_bytes` limits the total uncompressed size of added and
modified files. Removed files contribute zero. This measures whole-file
replacement payloads, excluding archive overhead and compression.

The archive comparison checks complete ZIP bytes when `--require-identical` is
supplied. It exits with 1 if the archives differ. Identical payloads may still
have different ZIP bytes across compression implementations.

## Operator acceptance reports

Add `"required_checks": ["clean_launch", "save_reload"]` to the policy to
require reported results. Generate a blank report for the exact package.

```powershell
python tools/create_release_evidence.py candidate.zip release-policy.json evidence.json --machine clean-windows-pc
python tools/check_release_package.py candidate.zip release-policy.json --evidence evidence.json
```

The report starts with every check set to `not_run`. After performing each
check, record `pass`, `fail` or `not_run` in the JSON. The checker requires
all requested checks to be `pass` and verifies the report's platform and
archive SHA-256 against the package. A changed archive requires a new report.
The machine label and outcomes are operator supplied. These checks validate
report consistency and package identity and cannot independently prove that
the game ran. Keep supporting logs and performance measurements separately.

Exit codes are 0 for a passing policy, 1 for policy violations, and 2 for invalid
input or an unreadable package. Successful checks and policy violations produce
JSON on standard output. Run the exported game on a clean target machine and
record gameplay, loading, and performance results separately before release.
