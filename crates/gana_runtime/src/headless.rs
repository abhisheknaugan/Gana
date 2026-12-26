use crate::{
    FixedClock, MeshCollision, PlaySession, RigidBoxMaterial, RigidContactTracker,
    RigidContactTransition, RigidDebugSnapshot, RigidStaticSurfaces, RigidStepStats,
    SceneRigidBoxes, TerrainCollision,
};
use gana_core::Scene;

pub const MAX_HEADLESS_TICKS: u64 = 10_000_000;

#[derive(Debug, Clone, PartialEq)]
pub struct HeadlessReport {
    pub ticks: u64,
    pub graph_signals: u64,
    pub trigger_events: u64,
    pub cinematic_events: u64,
    pub audio_interactions: u64,
    pub final_position: [f32; 3],
    /// Largest absolute authored distance-limit error sampled initially and after ticks.
    pub peak_distance_limit_error: f32,
    /// Non-cryptographic digest of ordered events and final object transforms.
    /// Exact float bits make comparisons most useful on the same build and platform.
    pub fingerprint: u64,
}

/// Opt-in settings for the experimental rigid-box acceptance runner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RigidHeadlessOptions {
    /// Treat authored static mesh ray colliders as solid triangle surfaces.
    pub mesh_surfaces: bool,
    /// Sweep translating boxes against static surfaces.
    pub sweeps: bool,
    /// Sample post-step overlaps for contact transitions. This adds query work.
    pub contact_events: bool,
    /// Maximum contact patches in the final debug snapshot. Zero disables it.
    pub debug_contact_limit: usize,
    /// Override center-distance projection passes, from 1 to 32.
    pub distance_limit_iterations: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RigidHeadlessReport {
    pub ticks: u64,
    pub dynamic_bodies: usize,
    pub changed_pose_updates: u64,
    pub contacts_began: u64,
    pub contacts_ended: u64,
    /// Peak absolute center-distance limit error, sampled at start and each tick.
    pub peak_distance_limit_error: f32,
    pub distance_limit_iterations: usize,
    pub worst_distance_limit: Option<RigidLimitPeak>,
    /// Largest sampled total kinetic energy and its tick, including tick zero.
    pub peak_kinetic_energy: RigidEnergyPeak,
    /// Highest-energy dynamic body at the total-energy peak, if one exists.
    pub peak_energy_body: Option<(u64, crate::RigidKineticEnergy)>,
    pub debug_snapshot: Option<RigidDebugSnapshot>,
    pub stats: RigidStepStats,
    /// Largest per-tick broad-phase candidate count.
    pub peak_candidate_pairs: RigidWorkPeak,
    /// Largest per-tick contact point solve count across bodies and surfaces.
    pub peak_contact_solves: RigidWorkPeak,
    /// Same-build diagnostic digest of simulation state and pose changes.
    pub fingerprint: u64,
}

/// A work counter and the first tick on which its peak was observed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RigidWorkPeak {
    pub tick: u64,
    pub count: usize,
}

/// Linear and angular energy at the tick with the greatest total energy.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RigidEnergyPeak {
    pub tick: u64,
    pub linear: f64,
    pub angular: f64,
}

impl RigidEnergyPeak {
    pub fn total(self) -> f64 {
        self.linear + self.angular
    }
}

/// The largest sampled rigid distance-limit violation, with its body pair and tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RigidLimitPeak {
    pub a: u64,
    pub b: u64,
    pub tick: u64,
    pub signed_error: f32,
}

impl RigidHeadlessReport {
    fn sample_work(&mut self, tick: u64, stats: RigidStepStats) {
        let contacts = stats
            .contact_point_solves
            .saturating_add(stats.terrain_contact_point_solves)
            .saturating_add(stats.mesh_contact_point_solves);
        if stats.candidate_pairs > self.peak_candidate_pairs.count {
            self.peak_candidate_pairs = RigidWorkPeak {
                tick,
                count: stats.candidate_pairs,
            };
        }
        if contacts > self.peak_contact_solves.count {
            self.peak_contact_solves = RigidWorkPeak {
                tick,
                count: contacts,
            };
        }
    }

    fn sample_world_energy(
        &mut self,
        tick: u64,
        world: &crate::RigidBoxWorld,
    ) -> Result<(), String> {
        let energy = world.kinetic_energy();
        let is_peak =
            tick == 0 || energy.linear + energy.angular > self.peak_kinetic_energy.total();
        self.sample_energy(tick, energy)?;
        if is_peak {
            self.peak_energy_body = world.highest_kinetic_energy_body();
        }
        Ok(())
    }

    fn sample_energy(
        &mut self,
        tick: u64,
        energy: crate::RigidKineticEnergy,
    ) -> Result<(), String> {
        let sample = RigidEnergyPeak {
            tick,
            linear: energy.linear,
            angular: energy.angular,
        };
        if !sample.total().is_finite() || sample.linear < 0. || sample.angular < 0. {
            return Err("Rigid kinetic energy is invalid".into());
        }
        if sample.total() > self.peak_kinetic_energy.total() {
            self.peak_kinetic_energy = sample;
        }
        Ok(())
    }

    fn sample_distance_limits(
        &mut self,
        tick: u64,
        diagnostics: &[crate::DistanceLimitDiagnostic],
    ) {
        for diagnostic in diagnostics {
            let peak = RigidLimitPeak {
                a: diagnostic.joint.a,
                b: diagnostic.joint.b,
                tick,
                signed_error: diagnostic.error,
            };
            let error = peak.signed_error.abs();
            if self
                .worst_distance_limit
                .is_none_or(|old| error > old.signed_error.abs())
            {
                self.worst_distance_limit = Some(peak);
            }
            self.peak_distance_limit_error = self.peak_distance_limit_error.max(error);
        }
    }
}

struct Fingerprint(u64);

impl Fingerprint {
    fn bytes(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
    }

    fn number(&mut self, value: u64) {
        self.bytes(&value.to_le_bytes());
    }

    fn floats(&mut self, values: [f32; 3]) {
        for value in values {
            self.bytes(&value.to_bits().to_le_bytes());
        }
    }
}

/// Run the opt-in rigid preview against an authored scene and reusable render
/// snapshot. The source scene remains unchanged. Surface sweeps cover translation.
pub fn run_rigid_headless(
    scene: &Scene,
    ticks: u64,
    options: RigidHeadlessOptions,
) -> Result<RigidHeadlessReport, String> {
    if ticks > MAX_HEADLESS_TICKS {
        return Err("Headless tick limit exceeded".into());
    }
    if options.debug_contact_limit > 65_536 {
        return Err("Invalid rigid debug contact limit".into());
    }
    let mut preview = SceneRigidBoxes::from_scene_boxes(scene)?;
    if let Some(iterations) = options.distance_limit_iterations {
        preview.set_distance_limit_iterations(iterations)?;
    }
    let terrain = TerrainCollision::new(scene)?;
    let meshes = if options.mesh_surfaces {
        scene.validate_mesh_ray_colliders()?;
        Some(MeshCollision::from_scene(scene, &scene.mesh_ray_colliders)?)
    } else {
        None
    };
    let surfaces = RigidStaticSurfaces {
        terrain: Some(&terrain),
        meshes: meshes.as_ref(),
    };
    let mut render = scene.clone();
    let bindings = preview.bind_preview_poses(&render)?;
    let mut clock = FixedClock::new(60., 4)?;
    let mut report = RigidHeadlessReport {
        ticks,
        dynamic_bodies: preview.interpolated_poses(1.)?.len(),
        distance_limit_iterations: preview.world().distance_limit_iterations(),
        ..Default::default()
    };
    report.sample_distance_limits(0, &preview.world().distance_limit_diagnostics());
    report.sample_world_energy(0, preview.world())?;
    let mut fingerprint = Fingerprint(0xcbf29ce484222325);
    fingerprint.bytes(b"gana-rigid-headless-v3");
    fingerprint.bytes(&[
        u8::from(options.mesh_surfaces),
        u8::from(options.sweeps),
        u8::from(options.contact_events),
    ]);
    fingerprint.number(ticks);
    fingerprint.number(preview.world().state_fingerprint());
    let mut contacts = RigidContactTracker::default();
    for tick in 0..ticks {
        let (plan, stats, changed) = preview.advance_frame_to_bound_scene(
            &mut clock,
            1. / 60.,
            &mut render,
            &bindings,
            Some((surfaces, RigidBoxMaterial::default())),
            options.sweeps,
        )?;
        if plan.steps != 1 {
            return Err("Rigid headless simulation did not advance exactly one tick".into());
        }
        report.sample_work(tick + 1, stats);
        report.stats.accumulate(stats);
        report.sample_world_energy(tick + 1, preview.world())?;
        report.sample_distance_limits(tick + 1, &preview.world().distance_limit_diagnostics());
        report.changed_pose_updates += changed.len() as u64;
        fingerprint.number(tick);
        fingerprint.number(preview.world().state_fingerprint());
        fingerprint.number(changed.len() as u64);
        for id in changed {
            fingerprint.number(id);
        }
        if options.contact_events {
            let events = contacts.sample_with_static_surfaces(preview.world(), surfaces)?;
            fingerprint.number(events.len() as u64);
            for event in events {
                let (kind, first, second) = match event {
                    RigidContactTransition::Began(a, b) => {
                        report.contacts_began += 1;
                        (0, a, b)
                    }
                    RigidContactTransition::Ended(a, b) => {
                        report.contacts_ended += 1;
                        (1, a, b)
                    }
                };
                fingerprint.number(kind);
                fingerprint.number(first);
                fingerprint.number(second);
            }
        }
    }
    report.fingerprint = fingerprint.0;
    if options.debug_contact_limit > 0 {
        report.debug_snapshot = Some(
            preview
                .world()
                .debug_snapshot(surfaces, options.debug_contact_limit)?,
        );
    }
    Ok(report)
}

/// Run an editor-independent scene for a bounded number of fixed ticks.
/// Event queues are drained each tick so long runs remain bounded.
pub fn run_headless(scene: &Scene, ticks: u64) -> Result<HeadlessReport, String> {
    if ticks > MAX_HEADLESS_TICKS {
        return Err("Headless tick limit exceeded".into());
    }
    let mut session = PlaySession::new(scene, [0.; 3])?;
    let mut report = HeadlessReport {
        ticks,
        graph_signals: 0,
        trigger_events: 0,
        cinematic_events: 0,
        audio_interactions: 0,
        final_position: [0.; 3],
        peak_distance_limit_error: session
            .distance_limit_diagnostics()
            .iter()
            .map(|d| d.error.abs())
            .fold(0., f32::max),
        fingerprint: 0,
    };
    let mut fingerprint = Fingerprint(0xcbf29ce484222325);
    fingerprint.bytes(b"gana-headless-v1");
    if !scene.box_distance_limits.is_empty() {
        fingerprint.bytes(b"box-distance-limits-v1");
        for diagnostic in session.distance_limit_diagnostics() {
            fingerprint.number(diagnostic.joint.a);
            fingerprint.number(diagnostic.joint.b);
            fingerprint.bytes(&diagnostic.joint.min_distance.to_bits().to_le_bytes());
            fingerprint.bytes(&diagnostic.joint.max_distance.to_bits().to_le_bytes());
        }
    }
    for tick in 0..ticks {
        let plan = session.advance(1. / 60.)?;
        if !scene.box_distance_limits.is_empty() {
            for diagnostic in session.distance_limit_diagnostics() {
                report.peak_distance_limit_error =
                    report.peak_distance_limit_error.max(diagnostic.error.abs());
                fingerprint.number(diagnostic.joint.a);
                fingerprint.number(diagnostic.joint.b);
                fingerprint.bytes(&diagnostic.current_distance.to_bits().to_le_bytes());
                fingerprint.bytes(&diagnostic.axial_speed.unwrap_or(0.).to_bits().to_le_bytes());
                fingerprint.bytes(&[u8::from(diagnostic.axial_speed.is_some())]);
            }
        }
        if plan.steps != 1 {
            return Err("Headless simulation did not advance exactly one tick".into());
        }
        fingerprint.number(tick);
        let signals = session.drain_graph_signals();
        report.graph_signals += signals.len() as u64;
        fingerprint.number(signals.len() as u64);
        for signal in signals {
            fingerprint.number(u64::from(signal));
        }
        let triggers = session.drain_trigger_events();
        report.trigger_events += triggers.len() as u64;
        fingerprint.number(triggers.len() as u64);
        for event in triggers {
            fingerprint.number(event.trigger);
            fingerprint.number(event.other);
            fingerprint.bytes(&[u8::from(event.entered)]);
        }
        let cues = session.drain_cinematic_events();
        report.cinematic_events += cues.len() as u64;
        fingerprint.number(cues.len() as u64);
        for cue in cues {
            fingerprint.number(cue.time.to_bits());
            fingerprint.number(cue.name.len() as u64);
            fingerprint.bytes(cue.name.as_bytes());
        }
        let audio = session.drain_audio_interactions();
        report.audio_interactions += audio.len() as u64;
        fingerprint.number(audio.len() as u64);
        for object in audio {
            fingerprint.number(object);
        }
        session.drain_ui_events().for_each(drop);
    }
    report.final_position = session.character().position;
    fingerprint.floats(report.final_position);
    let mut objects: Vec<_> = session.scene().objects.iter().collect();
    objects.sort_unstable_by_key(|object| object.id);
    fingerprint.number(objects.len() as u64);
    for object in objects {
        fingerprint.number(object.id);
        fingerprint.floats(object.transform.position);
        fingerprint.floats(object.transform.rotation);
        fingerprint.floats(object.transform.scale);
    }
    report.fingerprint = fingerprint.0;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ExecLink, ExecPort, Graph, GraphNode, NodeKind};

    #[test]
    fn energy_peak_retains_first_tie_and_rejects_invalid_samples() {
        let mut report = RigidHeadlessReport::default();
        report
            .sample_energy(
                1,
                crate::RigidKineticEnergy {
                    linear: 3.,
                    angular: 2.,
                },
            )
            .unwrap();
        report
            .sample_energy(
                2,
                crate::RigidKineticEnergy {
                    linear: 5.,
                    angular: 0.,
                },
            )
            .unwrap();
        assert_eq!(
            report.peak_kinetic_energy,
            RigidEnergyPeak {
                tick: 1,
                linear: 3.,
                angular: 2.
            }
        );
        assert!(report
            .sample_energy(
                3,
                crate::RigidKineticEnergy {
                    linear: f64::NAN,
                    angular: 0.
                }
            )
            .is_err());
        assert!(report
            .sample_energy(
                3,
                crate::RigidKineticEnergy {
                    linear: -1.,
                    angular: 2.
                }
            )
            .is_err());
        assert_eq!(report.peak_kinetic_energy.tick, 1);
    }

    #[test]
    fn rigid_work_peaks_include_all_contact_sources_and_keep_first_tie() {
        let mut report = RigidHeadlessReport::default();
        let stats = RigidStepStats {
            candidate_pairs: 4,
            contact_point_solves: 2,
            terrain_contact_point_solves: 3,
            mesh_contact_point_solves: 5,
            ..Default::default()
        };
        report.sample_work(1, stats);
        report.sample_work(2, stats);
        assert_eq!(
            report.peak_candidate_pairs,
            RigidWorkPeak { tick: 1, count: 4 }
        );
        assert_eq!(
            report.peak_contact_solves,
            RigidWorkPeak { tick: 1, count: 10 }
        );
        report.sample_work(
            3,
            RigidStepStats {
                candidate_pairs: 6,
                ..Default::default()
            },
        );
        assert_eq!(report.peak_candidate_pairs.tick, 3);
        assert_eq!(report.peak_contact_solves.tick, 1);
    }

    #[test]
    fn rigid_headless_rejects_continuous_pair_scenes() {
        let scene = Scene {
            continuous_box_collisions: true,
            ..Default::default()
        };
        let error = run_rigid_headless(&scene, 0, RigidHeadlessOptions::default()).unwrap_err();
        assert!(error.contains("continuous box-to-box"));
        assert!(scene.continuous_box_collisions);
    }

    #[test]
    fn rigid_headless_replays_saved_scene_without_mutation() {
        use gana_core::{BoxBody, BoxCollider, SceneObject, Transform};
        let mut scene = Scene::default();
        for (id, y, half, body) in [
            (1, 2., [0.5; 3], Some(BoxBody::default())),
            (2, -0.5, [5., 0.5, 5.], None),
        ] {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: id.to_string(),
                transform: Transform {
                    position: [0., y, 0.],
                    ..Default::default()
                },
            });
            scene.box_colliders.push(BoxCollider {
                object: id,
                half_extents: half,
                trigger: false,
                body,
            });
        }
        let original = scene.clone();
        let restored =
            gana_core::scene_io::decode(&gana_core::scene_io::encode(&scene).unwrap()).unwrap();
        let options = RigidHeadlessOptions {
            mesh_surfaces: true,
            sweeps: true,
            ..Default::default()
        };
        let report = run_rigid_headless(&restored, 120, options).unwrap();
        assert_eq!(report, run_rigid_headless(&scene, 120, options).unwrap());
        assert_eq!(report.dynamic_bodies, 1);
        assert!(report.changed_pose_updates > 0 && report.stats.manifold_solves > 0);
        assert_eq!(scene, original);
        assert!(run_rigid_headless(&scene, MAX_HEADLESS_TICKS + 1, options).is_err());
        let sampled = run_rigid_headless(
            &scene,
            120,
            RigidHeadlessOptions {
                contact_events: true,
                ..options
            },
        )
        .unwrap();
        assert!(sampled.contacts_began > 0);
        assert_eq!(report.contacts_began, 0);
        assert_eq!(report.contacts_ended, 0);
        assert_ne!(sampled.fingerprint, report.fingerprint);
    }

    #[test]
    fn rigid_fingerprint_covers_initial_state_and_options_without_ticks() {
        use gana_core::{BoxBody, BoxCollider, SceneObject, Transform};
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Body".into(),
            transform: Transform::default(),
        });
        scene.box_colliders.push(BoxCollider {
            object: 1,
            half_extents: [0.5; 3],
            trigger: false,
            body: Some(BoxBody::default()),
        });
        let options = RigidHeadlessOptions::default();
        let baseline = run_rigid_headless(&scene, 0, options).unwrap().fingerprint;
        scene.objects[0].transform.position[0] = 1.;
        assert_ne!(
            baseline,
            run_rigid_headless(&scene, 0, options).unwrap().fingerprint
        );
        scene.objects[0].transform.position[0] = 0.;
        let sweeps = RigidHeadlessOptions {
            sweeps: true,
            ..options
        };
        assert_ne!(
            baseline,
            run_rigid_headless(&scene, 0, sweeps).unwrap().fingerprint
        );
    }

    #[test]
    fn rigid_debug_snapshot_includes_terrain_contacts() {
        use gana_core::{
            BoxBody, BoxCollider, HeightField, MeshAsset, SceneObject, TerrainAsset, Transform,
        };
        let mut scene = Scene::default();
        let field = HeightField::flat(3, 3, 1., 0.).unwrap();
        let mesh = scene
            .add_asset(MeshAsset::new("Terrain".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(TerrainAsset { mesh, field });
        for (id, position, asset) in [(1, [0.5, 0.25, 0.5], None), (2, [0.; 3], Some(mesh))] {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: asset,
                material: None,
                name: id.to_string(),
                transform: Transform {
                    position,
                    ..Default::default()
                },
            });
        }
        scene.box_colliders.push(BoxCollider {
            object: 1,
            half_extents: [0.5; 3],
            trigger: false,
            body: Some(BoxBody::default()),
        });
        let options = RigidHeadlessOptions {
            debug_contact_limit: 4,
            ..Default::default()
        };
        let snapshot = run_rigid_headless(&scene, 0, options)
            .unwrap()
            .debug_snapshot
            .unwrap();
        assert!(snapshot
            .contacts
            .iter()
            .any(|c| c.source == crate::RigidDebugContactSource::Terrain));
        assert!(run_rigid_headless(
            &scene,
            0,
            RigidHeadlessOptions {
                debug_contact_limit: 65_537,
                ..options
            }
        )
        .is_err());
    }

    #[test]
    fn rigid_headless_mesh_surfaces_are_explicit() {
        use gana_core::{BoxBody, BoxCollider, Mesh, MeshAsset, SceneObject, Transform};
        let mut scene = Scene::default();
        let mesh = Mesh::new(
            vec![[-5., 0., -5.], [5., 0., -5.], [0., 0., 5.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let asset = scene
            .add_asset(MeshAsset::new("Floor".into(), mesh).unwrap())
            .unwrap();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Body".into(),
            transform: Transform {
                position: [0., 2., 0.],
                ..Default::default()
            },
        });
        scene.objects.push(SceneObject {
            id: 2,
            parent: None,
            mesh: Some(asset),
            material: None,
            name: "Floor".into(),
            transform: Transform::default(),
        });
        scene.box_colliders.push(BoxCollider {
            object: 1,
            half_extents: [0.5; 3],
            trigger: false,
            body: Some(BoxBody::default()),
        });
        scene.mesh_ray_colliders.push(2);
        scene.objects[0].transform.position[1] = 0.25;
        let snapshot = run_rigid_headless(
            &scene,
            0,
            RigidHeadlessOptions {
                mesh_surfaces: true,
                debug_contact_limit: 1,
                ..Default::default()
            },
        )
        .unwrap()
        .debug_snapshot
        .unwrap();
        assert_eq!(snapshot.total_contacts, 1);
        assert_eq!(
            snapshot.contacts[0].source,
            crate::RigidDebugContactSource::Mesh
        );
        scene.objects[0].transform.position[1] = 2.;
        let without = run_rigid_headless(&scene, 90, RigidHeadlessOptions::default()).unwrap();
        let with = run_rigid_headless(
            &scene,
            90,
            RigidHeadlessOptions {
                mesh_surfaces: true,
                sweeps: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(without.stats.mesh_sweeps, 0);
        assert!(with.stats.mesh_sweep_hits > 0, "{:?}", with.stats);
        let discrete = run_rigid_headless(
            &scene,
            90,
            RigidHeadlessOptions {
                mesh_surfaces: true,
                sweeps: false,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            discrete.stats.mesh_manifold_solves > 0,
            "{:?}",
            discrete.stats
        );
        assert_ne!(without.fingerprint, with.fingerprint);
    }

    #[test]
    fn headless_scene_runs_graph_and_bounds_work() {
        let graph = Graph {
            nodes: vec![
                GraphNode {
                    id: 1,
                    kind: NodeKind::Tick,
                },
                GraphNode {
                    id: 2,
                    kind: NodeKind::Emit(7),
                },
            ],
            exec: vec![ExecLink {
                from: 1,
                port: ExecPort::Next,
                to: 2,
            }],
            data: vec![],
        };
        let scene = Scene {
            visual_graph: Some(graph.encode().unwrap()),
            ..Default::default()
        };
        let report = run_headless(&scene, 120).unwrap();
        assert_eq!(report.ticks, 120);
        assert_eq!(report.graph_signals, 120);
        assert!(run_headless(&scene, MAX_HEADLESS_TICKS + 1).is_err());
    }

    #[test]
    fn fingerprint_detects_changed_events_with_identical_counts() {
        let make_scene = |signal| {
            let graph = Graph {
                nodes: vec![
                    GraphNode {
                        id: 1,
                        kind: NodeKind::Tick,
                    },
                    GraphNode {
                        id: 2,
                        kind: NodeKind::Emit(signal),
                    },
                ],
                exec: vec![ExecLink {
                    from: 1,
                    port: ExecPort::Next,
                    to: 2,
                }],
                data: vec![],
            };
            Scene {
                visual_graph: Some(graph.encode().unwrap()),
                ..Default::default()
            }
        };
        let scene = make_scene(7);
        let first = run_headless(&scene, 60).unwrap();
        let repeat = run_headless(&scene, 60).unwrap();
        let changed = run_headless(&make_scene(8), 60).unwrap();
        assert_eq!(first, repeat);
        assert_eq!(first.graph_signals, changed.graph_signals);
        assert_ne!(first.fingerprint, changed.fingerprint);
    }

    #[test]
    fn fingerprint_tracks_final_poses_in_stable_id_order() {
        use gana_core::{SceneObject, Transform};
        let make_object = |id, x| SceneObject {
            id,
            parent: None,
            mesh: None,
            material: None,
            name: format!("Object {id}"),
            transform: Transform {
                position: [x, 0., 0.],
                ..Default::default()
            },
        };
        let mut scene = Scene {
            objects: vec![make_object(2, 2.), make_object(1, 1.)],
            ..Default::default()
        };
        let original = run_headless(&scene, 0).unwrap().fingerprint;
        scene.objects.reverse();
        assert_eq!(original, run_headless(&scene, 0).unwrap().fingerprint);
        scene.objects[0].transform.position[0] += 1.;
        assert_ne!(original, run_headless(&scene, 0).unwrap().fingerprint);
    }
}
