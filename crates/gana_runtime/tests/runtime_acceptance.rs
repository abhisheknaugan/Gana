//! A repeatable editor-independent creation-to-play acceptance fixture.

use gana_core::{
    scene_io, AudioClip, AudioEmitter, BoxBody, BoxCollider, Scene, SceneAudioClip, SceneObject,
    Transform,
};
use gana_runtime::{
    ExecLink, ExecPort, Graph, GraphNode, NodeKind, PlaySession, SceneAudio, TriggerEvent,
};

fn object(id: u64, position: [f32; 3]) -> SceneObject {
    SceneObject {
        id,
        parent: None,
        mesh: None,
        material: None,
        name: format!("Acceptance object {id}"),
        transform: Transform {
            position,
            ..Transform::default()
        },
    }
}

fn authored_scene() -> Scene {
    let graph = Graph {
        nodes: vec![
            GraphNode {
                id: 1,
                kind: NodeKind::Tick,
            },
            GraphNode {
                id: 2,
                kind: NodeKind::Emit(17),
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
        objects: vec![
            object(1, [0., -0.5, 0.]),
            object(2, [0., 1.25, 0.]),
            object(3, [0., 3., 0.]),
            object(4, [0.; 3]),
        ],
        box_colliders: vec![
            BoxCollider {
                object: 1,
                half_extents: [5., 0.5, 5.],
                trigger: false,
                body: None,
            },
            BoxCollider {
                object: 2,
                half_extents: [1., 0.1, 1.],
                trigger: true,
                body: None,
            },
            BoxCollider {
                object: 3,
                half_extents: [0.25; 3],
                trigger: false,
                body: Some(BoxBody::default()),
            },
        ],
        audio_clips: vec![SceneAudioClip {
            id: 1,
            clip: AudioClip::new(48_000, 1, vec![0.2; 64]).unwrap(),
        }],
        audio_emitters: vec![AudioEmitter {
            object: 4,
            clip: 1,
            looping: true,
            spatial: false,
            ..AudioEmitter::default()
        }],
        visual_graph: Some(graph.encode().unwrap()),
        ..Scene::default()
    }
}

#[derive(Debug, PartialEq)]
struct Run {
    position: [f32; 3],
    signals: Vec<u32>,
    triggers: Vec<TriggerEvent>,
    audio_hash: u64,
    audible: bool,
}

fn run(scene: &Scene, frames_per_tick: u32, ticks: usize) -> Run {
    let mut play =
        PlaySession::new_with_colliders(scene, [4., 0., 4.], &scene.box_colliders).unwrap();
    let mut audio = SceneAudio::new(scene, 48_000).unwrap();
    let mut result = Run {
        position: [0.; 3],
        signals: Vec::new(),
        triggers: Vec::new(),
        audio_hash: 0xcbf29ce484222325,
        audible: false,
    };
    let mut output = vec![0.; 1600]; // 800 stereo frames per 60 Hz tick.
    for _ in 0..ticks {
        for _ in 0..frames_per_tick {
            let plan = play
                .advance(1. / (60. * f64::from(frames_per_tick)))
                .unwrap();
            if plan.steps == 0 {
                continue;
            }
            assert_eq!(plan.steps, 1);
            result.signals.extend(play.drain_graph_signals());
            result.triggers.extend(play.drain_trigger_events());
            audio
                .update_positions_timed(play.scene(), 1. / 60.)
                .unwrap();
            audio.render(&mut output).unwrap();
            for &sample in &output {
                assert!(sample.is_finite());
                result.audible |= sample.abs() > 0.001;
                result.audio_hash ^= u64::from(sample.to_bits());
                result.audio_hash = result.audio_hash.wrapping_mul(0x100000001b3);
            }
        }
    }
    result.position = play
        .scene()
        .objects
        .iter()
        .find(|o| o.id == 3)
        .unwrap()
        .transform
        .position;
    result
}

#[test]
fn authored_scene_round_trip_runs_physics_graph_triggers_and_audio_repeatably() {
    let scene = authored_scene();
    let restored = scene_io::decode(&scene_io::encode(&scene).unwrap()).unwrap();
    let baseline = run(&scene, 1, 120);
    assert_eq!(baseline, run(&restored, 1, 120));
    assert_eq!(baseline, run(&restored, 2, 120));
    assert_eq!(baseline.signals, vec![17; 120]);
    assert_eq!(
        baseline.triggers,
        vec![
            TriggerEvent {
                trigger: 2,
                other: 3,
                entered: true
            },
            TriggerEvent {
                trigger: 2,
                other: 3,
                entered: false
            },
        ]
    );
    assert!((baseline.position[1] - 0.25).abs() < 0.01);
    assert!(baseline.audible);
}

#[test]
fn sustained_play_keeps_contacts_settled_and_outputs_repeatable() {
    let scene = authored_scene();
    let restored = scene_io::decode(&scene_io::encode(&scene).unwrap()).unwrap();
    let result = run(&restored, 1, 1_800);
    assert_eq!(result, run(&restored, 2, 1_800));
    assert_eq!(result.signals.len(), 1_800);
    assert_eq!(result.triggers.len(), 2);
    assert!((result.position[1] - 0.25).abs() < 0.01);
    assert!(result.audible);
    // Preview must not mutate the authored scene.
    assert_eq!(restored.objects[2].transform.position, [0., 3., 0.]);
}

#[test]
fn play_session_distance_joints_are_runtime_only_and_inspectable() {
    let scene = Scene {
        objects: vec![object(1, [0., 5., 0.]), object(2, [4., 5., 0.])],
        box_colliders: [1, 2]
            .into_iter()
            .map(|object| BoxCollider {
                object,
                half_extents: [0.25; 3],
                trigger: false,
                body: Some(BoxBody::default()),
            })
            .collect(),
        ..Default::default()
    };
    let mut play =
        PlaySession::new_with_colliders(&scene, [100., 0., 100.], &scene.box_colliders).unwrap();
    let joint = gana_runtime::DistanceJoint {
        a: 1,
        b: 2,
        distance: 3.,
    };
    play.set_box_solver_iterations(8).unwrap();
    assert!(play.set_box_solver_iterations(0).is_err());
    play.add_distance_joint(joint).unwrap();
    assert!(play.add_distance_joint(joint).is_err());
    assert_eq!(play.distance_joint_diagnostics()[0].error, 1.);
    play.advance(1. / 60.).unwrap();
    assert!(play.distance_joint_diagnostics()[0].error.abs() < 0.001);
    assert_eq!(scene.objects[1].transform.position, [4., 5., 0.]);
    assert_eq!(play.remove_distance_joint(2, 1), Some(joint));
    assert!(play.distance_joint_diagnostics().is_empty());
}
