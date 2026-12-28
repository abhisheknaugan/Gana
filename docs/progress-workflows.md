# Progress checklist workflows

Active progress follows the [engineering reform](engineering-reform.md). Update build, integration and qualification evidence as work proceeds, then regenerate the dashboard with the Rust tool. The V1 workflow below is historical.

## Version-one release tracking

The [V1 scope](v1-scope.md) is the release contract. The [release catalog](v1-release.json) contains stable requirement and gate IDs, declared targets and acceptance status. The [routing map](v1-check-routing.json) associates each historical checklist feature with related V1 requirements. Checks inherit their feature's routing. A related check provides navigation and does not verify a release gate.

Gates begin as `unassessed` until reviewed. Set a reviewed, incomplete gate to `open` with a `review` reference to its requirement heading in the [readiness review](v1-readiness-review.md). Set it to `verified` only after the full acceptance behavior passes on every declared target. A verified gate requires an `evidence` array with one record per target. Each record contains a repository-relative report `path`, reproducible `command`, `target` and ISO `date`. Reports should record the revision, environment, result and relevant limitations. A file existing is not proof that its results are correct. Review the report and rerun checks when behavior changes.

When changing the scope, review the corresponding gates and target lists, preserve existing IDs where meaning is unchanged, update the routing and record the new scope digest after review. Print the digest with `python tools/v1_tracking.py --scope-hash` and update `scope_sha256` in the release catalog. New checklist groups and features must be routed explicitly. Reassess affected verified gates when their evidence becomes stale.

```powershell
python tools/v1_tracking.py --requirement V1-10
python tools/build_progress.py
python tools/build_guide.py
python tools/build_progress.py --check
python tools/build_guide.py --check
```

The dashboard shows V1 acceptance status separately from historical checklist progress. A requirement is verified only when all its gates are verified. Unassessed means the release evidence has not been reviewed.

## Historical checklist

The dashboard counts each catalog check equally. Its percentage describes the current checklist, and can change when checks are added or removed. It does not measure release readiness.

Inspect the current evidence locations

```powershell
python tools/audit_progress.py
python tools/audit_progress.py --group rendering --details
python tools/audit_progress.py --ambiguous-only
```

The audit validates catalog references. Detailed reports include every matching source line. Use `--ambiguous-only` to find references matching multiple lines and review whether a more specific symbol would help. A source match does not prove that a test ran or passed. Run the relevant tests separately before marking a check verified.

Compare two saved catalog snapshots

```powershell
python tools/compare_progress.py previous.json current.json
```

The report lists added and removed checks, status changes and evidence changes. Evidence changes are reported even when a check keeps the same status. A check is identified by its group ID, feature name and check name. Renaming one of these appears as a removal and an addition. The before and after totals show how changes to the catalog affect the denominator.

After editing `docs/progress.json`, regenerate and check the dashboard

```powershell
python tools/build_progress.py
python tools/build_progress.py --check
```
