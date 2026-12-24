# Progress checklist workflows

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
