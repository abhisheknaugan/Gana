//! Run the opt-in rigid-box acceptance path without a graphics device.
use gana_core::scene_io;
use gana_runtime::{
    run_rigid_headless, RigidDebugContactSource, RigidHeadlessOptions, MAX_HEADLESS_TICKS,
};
use std::io::Read;

const USAGE: &str = "Usage: gana_rigid_headless SCENE_OR_BUNDLE [TICKS] [--mesh-surfaces] [--sweeps] [--contact-events] [--debug-contacts LIMIT] [--distance-limit-passes 1..32] [--verify-repeat] [--expect-fingerprint HEX16] [--max-distance-limit-error UNITS] [--max-kinetic-energy ENERGY] [--max-candidate-pairs-per-tick COUNT] [--max-contact-solves-per-tick COUNT] [--json]";

fn run() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let path = args.next().ok_or(USAGE)?;
    let mut ticks = None;
    let mut options = RigidHeadlessOptions::default();
    let mut repeat = false;
    let mut json = false;
    let mut expected = None;
    let mut max_distance_error: Option<f32> = None;
    let mut max_kinetic_energy: Option<f64> = None;
    let mut max_pairs: Option<usize> = None;
    let mut max_contacts: Option<usize> = None;
    while let Some(arg) = args.next() {
        if arg == "--mesh-surfaces" && !options.mesh_surfaces {
            options.mesh_surfaces = true;
        } else if arg == "--sweeps" && !options.sweeps {
            options.sweeps = true;
        } else if arg == "--contact-events" && !options.contact_events {
            options.contact_events = true;
        } else if arg == "--debug-contacts" && options.debug_contact_limit == 0 {
            let value = args.next().ok_or(USAGE)?;
            options.debug_contact_limit =
                value.to_str().ok_or(USAGE)?.parse().map_err(|_| USAGE)?;
            if !(1..=65_536).contains(&options.debug_contact_limit) {
                return Err(USAGE.into());
            }
        } else if arg == "--distance-limit-passes" && options.distance_limit_iterations.is_none() {
            let value = args.next().ok_or(USAGE)?;
            let passes: usize = value.to_str().ok_or(USAGE)?.parse().map_err(|_| USAGE)?;
            if !(1..=32).contains(&passes) {
                return Err(USAGE.into());
            }
            options.distance_limit_iterations = Some(passes);
        } else if arg == "--max-distance-limit-error" && max_distance_error.is_none() {
            let value = args.next().ok_or(USAGE)?;
            max_distance_error = Some(
                value
                    .to_str()
                    .and_then(|s| s.parse::<f32>().ok())
                    .filter(|v| v.is_finite() && *v >= 0.)
                    .ok_or("Invalid distance error budget")?,
            );
        } else if arg == "--max-candidate-pairs-per-tick" && max_pairs.is_none() {
            max_pairs = Some(
                args.next()
                    .ok_or(USAGE)?
                    .to_str()
                    .ok_or(USAGE)?
                    .parse()
                    .map_err(|_| USAGE)?,
            );
        } else if arg == "--max-contact-solves-per-tick" && max_contacts.is_none() {
            max_contacts = Some(
                args.next()
                    .ok_or(USAGE)?
                    .to_str()
                    .ok_or(USAGE)?
                    .parse()
                    .map_err(|_| USAGE)?,
            );
        } else if arg == "--max-kinetic-energy" && max_kinetic_energy.is_none() {
            let value = args.next().ok_or(USAGE)?;
            max_kinetic_energy = Some(
                value
                    .to_str()
                    .and_then(|s| s.parse::<f64>().ok())
                    .filter(|v| v.is_finite() && *v >= 0.)
                    .ok_or("Invalid kinetic energy budget")?,
            );
        } else if arg == "--verify-repeat" && !repeat {
            repeat = true;
        } else if arg == "--json" && !json {
            json = true;
        } else if arg == "--expect-fingerprint" && expected.is_none() {
            let value = args.next().ok_or(USAGE)?;
            let hex = value.to_str().ok_or(USAGE)?;
            if hex.len() != 16 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(USAGE.into());
            }
            expected = Some(u64::from_str_radix(hex, 16).map_err(|_| USAGE)?);
        } else if ticks.is_none() {
            ticks = Some(
                arg.to_str()
                    .ok_or(USAGE)?
                    .parse::<u64>()
                    .map_err(|_| USAGE)?,
            );
        } else {
            return Err(USAGE.into());
        }
    }
    let ticks = ticks.unwrap_or(600);
    if ticks > MAX_HEADLESS_TICKS {
        return Err("Tick limit exceeded".into());
    }
    let path = std::path::Path::new(&path);
    let scene = if path.is_dir() {
        scene_io::load_bundle(path)?
    } else {
        let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
        let mut text = String::new();
        file.take(scene_io::MAX_SCENE_BYTES as u64 + 1)
            .read_to_string(&mut text)
            .map_err(|error| error.to_string())?;
        scene_io::decode(&text)?
    };
    let report = run_rigid_headless(&scene, ticks, options)?;
    if expected.is_some_and(|value| value != report.fingerprint) {
        return Err(format!(
            "Rigid fingerprint mismatch, got {:016x}",
            report.fingerprint
        ));
    }
    if repeat && run_rigid_headless(&scene, ticks, options)? != report {
        return Err("Repeated rigid runs produced different results".into());
    }
    let stats = report.stats;
    let distance_budget_passed =
        max_distance_error.is_none_or(|limit| report.peak_distance_limit_error <= limit);
    let energy_budget_passed =
        max_kinetic_energy.is_none_or(|limit| report.peak_kinetic_energy.total() <= limit);
    let work_budget_passed = max_pairs
        .is_none_or(|limit| report.peak_candidate_pairs.count <= limit)
        && max_contacts.is_none_or(|limit| report.peak_contact_solves.count <= limit);
    if json {
        let energy_body = report.peak_energy_body.map_or(json::Null, |(id, energy)| {
            json::object! { id: id, linear: energy.linear, angular: energy.angular, total: energy.linear + energy.angular }
        });
        let worst_limit = report.worst_distance_limit.map_or(json::Null, |peak| {
            json::object! { a: peak.a, b: peak.b, tick: peak.tick, signed_error: peak.signed_error }
        });
        let debug = report.debug_snapshot.as_ref().map_or(json::Null, |snapshot| {
            let contacts: Vec<_> = snapshot.contacts.iter().map(|contact| {
                let source = match contact.source {
                    RigidDebugContactSource::Body => "body",
                    RigidDebugContactSource::Terrain => "terrain",
                    RigidDebugContactSource::Mesh => "mesh",
                };
                json::object! { first: contact.first, second: contact.second, source: source,
                    normal: contact.normal.to_vec(), penetration: contact.penetration,
                    points: contact.points.iter().map(|p| p.to_vec()).collect::<Vec<_>>() }
            }).collect();
            json::object! { total_contacts: snapshot.total_contacts, contacts: contacts,
                linear_energy: snapshot.kinetic_energy.linear, angular_energy: snapshot.kinetic_energy.angular }
        });
        let output = json::object! {
            version: 1, ticks: report.ticks, dynamic_bodies: report.dynamic_bodies,
            peak_candidate_pairs: json::object! { tick: report.peak_candidate_pairs.tick, count: report.peak_candidate_pairs.count },
            peak_contact_solves: json::object! { tick: report.peak_contact_solves.tick, count: report.peak_contact_solves.count },
            work_budget_passed: work_budget_passed,
            changed_pose_updates: report.changed_pose_updates,
            contacts_began: report.contacts_began, contacts_ended: report.contacts_ended,
            peak_distance_limit_error: report.peak_distance_limit_error,
            worst_distance_limit: worst_limit,
            distance_limit_iterations: report.distance_limit_iterations,
            distance_limit_budget_passed: distance_budget_passed,
            peak_kinetic_energy: json::object! {
                tick: report.peak_kinetic_energy.tick,
                linear: report.peak_kinetic_energy.linear,
                angular: report.peak_kinetic_energy.angular,
                total: report.peak_kinetic_energy.total(),
                highest_body: energy_body
            },
            kinetic_energy_budget_passed: energy_budget_passed,
            mesh_surfaces: options.mesh_surfaces, sweeps: options.sweeps,
            contact_events: options.contact_events,
            debug_snapshot: debug,
            repeat_verified: repeat, fingerprint_verified: expected.is_some(),
            fingerprint: format!("{:016x}", report.fingerprint),
            substeps: stats.substeps, candidate_pairs: stats.candidate_pairs,
            manifold_solves: stats.manifold_solves, contact_point_solves: stats.contact_point_solves,
            distance_limit_solves: stats.distance_limit_solves,
            terrain_manifold_solves: stats.terrain_manifold_solves,
            terrain_contact_point_solves: stats.terrain_contact_point_solves,
            terrain_sweeps: stats.terrain_sweeps, terrain_sweep_hits: stats.terrain_sweep_hits,
            terrain_sweep_rotation_fallbacks: stats.terrain_sweep_rotation_fallbacks,
            terrain_sweep_budget_exhaustions: stats.terrain_sweep_budget_exhaustions,
            terrain_contact_queries: stats.terrain_contact_queries,
            terrain_contact_refreshes: stats.terrain_contact_refreshes,
            mesh_manifold_solves: stats.mesh_manifold_solves,
            mesh_contact_point_solves: stats.mesh_contact_point_solves,
            mesh_sweeps: stats.mesh_sweeps, mesh_sweep_hits: stats.mesh_sweep_hits,
            mesh_sweep_rotation_fallbacks: stats.mesh_sweep_rotation_fallbacks,
            mesh_sweep_budget_exhaustions: stats.mesh_sweep_budget_exhaustions,
            mesh_contact_queries: stats.mesh_contact_queries,
            mesh_contact_refreshes: stats.mesh_contact_refreshes
        };
        println!("{}", json::stringify(output));
    } else {
        println!(
            "Distance limit passes: {}",
            report.distance_limit_iterations
        );
        if let Some(peak) = report.worst_distance_limit {
            println!(
                "Worst distance limit: {} / {} at tick {} (signed error {})",
                peak.a, peak.b, peak.tick, peak.signed_error
            );
        }
        println!("Ticks: {}\nDynamic bodies: {}\nChanged pose updates: {}\nSolver: {:?}\nFingerprint: {:016x}",
            report.ticks, report.dynamic_bodies, report.changed_pose_updates, stats, report.fingerprint);
        println!(
            "Peak candidate pairs: {:?}
Peak contact solves: {:?}",
            report.peak_candidate_pairs, report.peak_contact_solves
        );
        if options.contact_events {
            println!(
                "Contacts began: {}\nContacts ended: {}",
                report.contacts_began, report.contacts_ended
            );
        }
        if let Some(snapshot) = &report.debug_snapshot {
            println!("Final contact snapshot: {snapshot:?}");
        }
        if repeat {
            println!("Repeat verification: passed");
        }
        println!(
            "Peak distance limit error: {}",
            report.peak_distance_limit_error
        );
        println!(
            "Peak kinetic energy: {} (linear {}, angular {}, tick {})",
            report.peak_kinetic_energy.total(),
            report.peak_kinetic_energy.linear,
            report.peak_kinetic_energy.angular,
            report.peak_kinetic_energy.tick
        );
        if let Some((id, energy)) = report.peak_energy_body {
            println!(
                "Highest-energy body at peak: {id} (linear {}, angular {})",
                energy.linear, energy.angular
            );
        }
    }
    if !work_budget_passed {
        return Err("Rigid per-tick work budget exceeded".into());
    }
    if !distance_budget_passed {
        return Err("Distance limit error budget exceeded".into());
    }
    if !energy_budget_passed {
        return Err("Kinetic energy budget exceeded".into());
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Gana rigid headless: {error}");
        std::process::exit(1);
    }
}
