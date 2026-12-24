# Benchmark workflows

Run a synthetic disk-backed traversal with
`cargo run --release -p gana_runtime --example world_traversal -- --side 12 --objects 4 --budget-kib 1024`.
The JSON reports load latency, update time, estimated resident memory, serialized
bytes and budget rejections. An insufficient budget can stop the traversal.
Add `--serialized-budget-kib N` to constrain serialized and decoded cell sizes
together. The output uses the `GANA_BENCH` prefix for extraction below.

Capture each benchmark run separately. Extract its record with an explicit local machine label

```powershell
python tools/extract_benchmark.py run1.txt run1.json --machine workstation
python tools/extract_benchmark.py run2.txt run2.json --machine workstation
python tools/extract_benchmark.py run3.txt run3.json --machine workstation
```

Summarize independent runs for the same workload and machine

```powershell
python tools/summarize_benchmarks.py --machine workstation run1.json run2.json run3.json > baseline.json
```

The summary contains median metrics, minimum and maximum values, median absolute deviation and the sample count. The machine label is supplied by the operator and does not verify hardware automatically.

Repeat the process for a candidate, then compare the summaries

```powershell
python tools/compare_benchmarks.py baseline.json candidate.json --relative 0.05
```

Add `--json` for a machine-readable comparison report. Comparison exits with 1 on regression and 2 on invalid input. Workloads, metric units and directions must match. Machine labels must match when present. Older unlabeled samples can still be compared with each other.

For an explicit machine budget, pass individual run files to `check_budgets.py` with the matching profile and `--machine` label. Duplicate paths and summaries are rejected as independent runs. Use a profile measured for your own hardware and workload.

Run `cargo run --release -p gana_runtime --example render_order_bench` to measure
synthetic linear asset lookup, indexed lookup including index construction, and
complete render planning including batch creation. These timings describe this
CPU workload only. Use release builds for comparisons.
