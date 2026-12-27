//! Verify a world streaming route using the runtime worker. Outputs JSON.
use gana_core::CellCoord;
use gana_runtime::{
    verify_world_traversal, StreamConfig, WorldBundle, WorldStreamOptions, WorldTraversalChurnKind,
    WorldTraversalChurnLimits, WorldTraversalMemoryKind, WorldTraversalMemoryLimits,
    WorldTraversalMotion, WorldTraversalStop,
};
use json::JsonValue;
use std::{io::Read, path::Path, time::Duration};

struct Route {
    config: StreamConfig,
    options: WorldStreamOptions,
    stops: Vec<WorldTraversalStop>,
    timeout: Duration,
    max_load_p95_ms: Option<f64>,
    max_cell_load: Option<Duration>,
    max_cell_reloads: Option<u64>,
    max_stop_elapsed: Option<Duration>,
    check_snapshot: bool,
    motion: Option<WorldTraversalMotion>,
    memory_limits: WorldTraversalMemoryLimits,
    churn_limits: WorldTraversalChurnLimits,
}

fn parse_route(path: &Path) -> Result<Route, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut text = String::new();
    file.take(1_048_577)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    if text.len() > 1_048_576 {
        return Err("Route file exceeds 1 MiB".into());
    }
    let doc = json::parse(&text).map_err(|e| e.to_string())?;
    let number = |key: &str| {
        doc[key]
            .as_f64()
            .filter(|v| v.is_finite())
            .ok_or_else(|| format!("Invalid {key}"))
    };
    let count = |key: &str| doc[key].as_usize().ok_or_else(|| format!("Invalid {key}"));
    let optional_budget = |key: &str| -> Result<Option<u64>, String> {
        if doc[key].is_null() {
            Ok(None)
        } else {
            doc[key]
                .as_u64()
                .filter(|v| *v > 0)
                .map(Some)
                .ok_or_else(|| format!("Invalid {key}"))
        }
    };
    let config = StreamConfig {
        load_distance: number("load_distance")?,
        unload_distance: number("unload_distance")?,
        max_resident: count("max_resident")?,
        max_in_flight: count("max_in_flight")?,
    };
    let options = WorldStreamOptions {
        serialized_cell_bytes: optional_budget("serialized_cell_bytes")?,
        estimated_cell_bytes: optional_budget("estimated_cell_bytes")?,
        terrain_cache_bytes: optional_budget("terrain_cache_bytes")?,
    };
    let timeout = optional_budget("timeout_ms")?.unwrap_or(5000);
    let check_snapshot = if doc["check_snapshot"].is_null() {
        false
    } else {
        doc["check_snapshot"]
            .as_bool()
            .ok_or("Invalid check_snapshot")?
    };
    let motion = match (
        optional_budget("motion_samples")?,
        optional_budget("motion_interval_ms")?,
    ) {
        (None, None) => None,
        (Some(samples), interval) => Some(WorldTraversalMotion {
            samples_per_segment: usize::try_from(samples).map_err(|_| "Invalid motion_samples")?,
            interval: Duration::from_millis(interval.unwrap_or(16)),
        }),
        (None, Some(_)) => return Err("motion_interval_ms requires motion_samples".into()),
    };
    let max_load_p95_ms = if doc["max_load_p95_ms"].is_null() {
        None
    } else {
        Some(number("max_load_p95_ms")?)
    };
    if max_load_p95_ms.is_some_and(|v: f64| v <= 0.) {
        return Err("Invalid max_load_p95_ms".into());
    }
    let max_stop_elapsed = if doc["max_stop_elapsed_ms"].is_null() {
        None
    } else {
        let ms = number("max_stop_elapsed_ms")?;
        if !(0.001..=3_600_000.).contains(&ms) {
            return Err("Invalid max_stop_elapsed_ms".into());
        }
        Some(Duration::from_secs_f64(ms / 1000.))
    };
    let max_cell_load = if doc["max_cell_load_ms"].is_null() {
        None
    } else {
        let ms = number("max_cell_load_ms")?;
        if !(0.001..=3_600_000.).contains(&ms) {
            return Err("Invalid max_cell_load_ms".into());
        }
        Some(Duration::from_secs_f64(ms / 1000.))
    };
    let max_cell_reloads = if doc["max_cell_reloads"].is_null() {
        None
    } else {
        Some(
            doc["max_cell_reloads"]
                .as_u64()
                .ok_or("Invalid max_cell_reloads")?,
        )
    };
    if !doc["stops"].is_array() {
        return Err("Invalid stops".into());
    }
    let list = doc["stops"].members();
    let mut stops = Vec::new();
    for stop in list {
        let observer = [
            stop["observer"][0].as_f64().ok_or("Invalid observer X")?,
            stop["observer"][1].as_f64().ok_or("Invalid observer Z")?,
        ];
        if stop["observer"].len() != 2 {
            return Err("Observer must contain two coordinates".into());
        }
        let mut required_cells = Vec::new();
        if !stop["required_cells"].is_null() && !stop["required_cells"].is_array() {
            return Err("Invalid required_cells".into());
        }
        for cell in stop["required_cells"].members() {
            if cell.len() != 2 {
                return Err("Cell must contain two coordinates".into());
            }
            required_cells.push(CellCoord {
                x: cell[0].as_i32().ok_or("Invalid cell X")?,
                z: cell[1].as_i32().ok_or("Invalid cell Z")?,
            });
        }
        if !stop["required_objects"].is_null() && !stop["required_objects"].is_array() {
            return Err("Invalid required_objects".into());
        }
        let required_objects = stop["required_objects"]
            .members()
            .map(|id| {
                id.as_str()
                    .and_then(|s| s.parse::<u64>().ok())
                    .or_else(|| id.as_u64())
                    .filter(|id| *id != 0)
                    .ok_or_else(|| "Invalid required object ID".to_string())
            })
            .collect::<Result<Vec<_>, _>>()?;
        stops.push(WorldTraversalStop {
            observer,
            required_cells,
            required_objects,
        });
    }
    let churn_limit = |key: &str| -> Result<Option<usize>, String> {
        if doc[key].is_null() {
            Ok(None)
        } else {
            doc[key]
                .as_usize()
                .map(Some)
                .ok_or_else(|| format!("Invalid {key}"))
        }
    };
    Ok(Route {
        config,
        options,
        stops,
        timeout: Duration::from_millis(timeout),
        max_load_p95_ms,
        max_cell_load,
        max_cell_reloads,
        max_stop_elapsed,
        check_snapshot,
        motion,
        churn_limits: WorldTraversalChurnLimits {
            installations: churn_limit("max_stop_installations")?,
            removals: churn_limit("max_stop_removals")?,
        },
        memory_limits: WorldTraversalMemoryLimits {
            serialized_bytes: optional_budget("max_peak_serialized_bytes")?,
            estimated_bytes: optional_budget("max_peak_estimated_bytes")?,
        },
    })
}

fn run() -> Result<bool, String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 2 {
        return Err("Usage: gana_world_traverse WORLD ROUTE.json".into());
    }
    let route = parse_route(Path::new(&args[1]))?;
    let report = verify_world_traversal(
        WorldBundle::open(&args[0])?,
        route.config,
        route.options,
        &route.stops,
        route.timeout,
        route.check_snapshot,
        route.motion,
    )?;
    let mut results = JsonValue::new_array();
    for stop in &report.stops {
        let mut missing = JsonValue::new_array();
        for cell in &stop.missing_cells {
            missing
                .push(json::array![cell.x, cell.z])
                .map_err(|e| e.to_string())?;
        }
        let mut errors = JsonValue::new_array();
        for error in &stop.errors {
            errors.push(error.as_str()).map_err(|e| e.to_string())?;
        }
        let mut missing_objects = JsonValue::new_array();
        for id in &stop.missing_objects {
            missing_objects
                .push(id.to_string())
                .map_err(|e| e.to_string())?;
        }
        let mut item = json::object! {
            observer: [stop.observer[0], stop.observer[1]], elapsed_ms: stop.elapsed.as_secs_f64() * 1000.,
            resident_cells: stop.resident_cells, serialized_bytes: stop.serialized_bytes,
            estimated_bytes: stop.estimated_bytes, peak_serialized_bytes: stop.peak_serialized_bytes,
            peak_estimated_bytes: stop.peak_estimated_bytes, budget_excluded: stop.budget_excluded,
            snapshot_checked: stop.snapshot_checked
        };
        item["missing_cells"] = missing;
        item["load_samples"] = stop.load_samples.into();
        item["installed_cells"] = stop.installed_cells.into();
        item["unloaded_cells"] = stop.unloaded_cells.into();
        item["reloaded_cells"] = stop.reloaded_cells.into();
        item["reload_counts"] = stop
            .reload_counts
            .iter()
            .map(|(cell, count)| {
                json::object! {
                    cell: [cell.x, cell.z], count: *count
                }
            })
            .collect::<Vec<_>>()
            .into();
        item["slowest_load"] = stop.slowest_load.map_or(json::Null, |peak| {
            json::object! { cell: [peak.cell.x, peak.cell.z], latency_ms: peak.latency.as_secs_f64() * 1000. }
        });
        item["missing_objects"] = missing_objects;
        item["errors"] = errors;
        results.push(item).map_err(|e| e.to_string())?;
    }
    let metrics = report.metrics;
    let p95_ms = metrics.latency_p95.as_secs_f64() * 1000.;
    let latency_passed = route
        .max_load_p95_ms
        .is_none_or(|limit| metrics.latency_samples > 0 && p95_ms <= limit);
    let violations = report.memory_budget_violations(route.memory_limits);
    let memory_passed = violations.is_empty();
    let time_violations = route
        .max_stop_elapsed
        .map_or_else(Vec::new, |limit| report.time_budget_violations(limit));
    let time_passed = time_violations.is_empty();
    let load_violations = route
        .max_cell_load
        .map_or_else(Vec::new, |limit| report.load_budget_violations(limit));
    let load_passed = load_violations.is_empty();
    let cell_reloads = report.cell_reloads();
    let reload_passed = route
        .max_cell_reloads
        .is_none_or(|limit| cell_reloads as u64 <= limit);
    let churn_violations = report.churn_budget_violations(route.churn_limits);
    let churn_passed = churn_violations.is_empty();
    let valid = report.is_valid()
        && report.metrics.budget_rejected == 0
        && report.stops.iter().all(|stop| stop.budget_excluded == 0)
        && churn_passed
        && latency_passed
        && memory_passed
        && time_passed
        && load_passed
        && reload_passed;
    let load_violations: Vec<_> = load_violations.iter().map(|v| json::object! {
        stop_index: v.stop_index, cell: [v.peak.cell.x, v.peak.cell.z],
        latency_ms: v.peak.latency.as_secs_f64() * 1000., limit_ms: v.limit.as_secs_f64() * 1000.
    }).collect();
    let time_violations: Vec<_> = time_violations.iter().map(|v| json::object! {
        stop_index: v.stop_index, elapsed_ms: v.elapsed.as_secs_f64() * 1000., limit_ms: v.limit.as_secs_f64() * 1000.
    }).collect();
    let memory_violations: Vec<_> = violations.iter().map(|v| {
        let kind = match v.kind {
            WorldTraversalMemoryKind::Serialized => "serialized",
            WorldTraversalMemoryKind::Estimated => "estimated",
        };
        json::object! { stop_index: v.stop_index, kind: kind, peak_bytes: v.peak_bytes, limit_bytes: v.limit_bytes }
    }).collect();
    let mut output = json::object! { version: 1, valid: valid, updates: metrics.updates,
    loaded: metrics.loaded, unloaded: metrics.unloaded, failed: metrics.failed,
    budget_rejected: metrics.budget_rejected, latency_p95_ms: p95_ms, latency_samples: metrics.latency_samples,
    latency_budget_passed: latency_passed, memory_budget_passed: memory_passed, memory_violations: memory_violations,
    time_budget_passed: time_passed, time_violations: time_violations };
    output["churn_budget_passed"] = churn_passed.into();
    output["churn_violations"] = churn_violations
        .iter()
        .map(|v| {
            let kind = match v.kind {
                WorldTraversalChurnKind::Installations => "installations",
                WorldTraversalChurnKind::Removals => "removals",
            };
            json::object! { stop_index: v.stop_index, kind: kind, count: v.count, limit: v.limit }
        })
        .collect::<Vec<_>>()
        .into();
    output["cell_load_budget_passed"] = load_passed.into();
    output["cell_load_violations"] = load_violations.into();
    output["cell_reloads"] = cell_reloads.into();
    output["reload_budget_passed"] = reload_passed.into();
    output["stops"] = results;
    println!("{}", output.dump());
    Ok(valid)
}

fn main() {
    match run() {
        Ok(true) => (),
        Ok(false) => std::process::exit(1),
        Err(error) => {
            eprintln!("Gana world traversal: {error}");
            std::process::exit(2);
        }
    }
}
