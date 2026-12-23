use gana_core::{
    AnimationClip, AnimationTrack, BoxBody, BoxCollider, CellCoord, Interpolation, Keyframe, Scene,
    SceneObject, TrackProperty, Transform,
};
use gana_runtime::{
    Action, AnimationMachine, AnimationState, Condition, DataLink, ExecLink, ExecPort, Graph,
    GraphNode, NavAgent, NavAgentState, NavMesh, NavObstacles, NodeKind, PlaySession, PlaybackMode,
    StreamConfig, StreamedWorld, Transition, TriggerEvent, WorldBundle,
};
use std::{
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};

// Owns only the freshly created directory used by this test.
struct TestWorld(PathBuf);
impl TestWorld {
    fn create() -> Self {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("gana-gameplay-test-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for TestWorld {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn object(id: u64, position: [f32; 3]) -> SceneObject {
    SceneObject {
        id,
        parent: None,
        mesh: None,
        material: None,
        name: format!("Object {id}"),
        transform: Transform {
            position,
            ..Default::default()
        },
    }
}

#[test]
fn streamed_gameplay_combines_navigation_animation_physics_and_graph() {
    let temp = TestWorld::create();
    let scene = Scene {
        objects: vec![
            object(1, [0., 1.6, 2.]),
            object(2, [4., 1., 4.]),
            object(3, [4., 2., 4.]),
            object(4, [12., 0., 1.]),
        ],
        box_colliders: vec![
            BoxCollider {
                object: 1,
                half_extents: [0.5; 3],
                trigger: false,
                body: None,
            },
            BoxCollider {
                object: 2,
                half_extents: [1., 0.2, 1.],
                trigger: true,
                body: None,
            },
            BoxCollider {
                object: 3,
                half_extents: [0.1; 3],
                trigger: false,
                body: Some(BoxBody::default()),
            },
        ],
        ..Default::default()
    };
    let bundle = WorldBundle::export_new(temp.0.join("bundle"), &scene, 10.).unwrap();
    let mut world = StreamedWorld::new(
        bundle,
        StreamConfig {
            load_distance: 0.,
            unload_distance: 1.,
            max_resident: 1,
            max_in_flight: 1,
        },
    )
    .unwrap();
    let wait_for = |world: &mut StreamedWorld, position, cell| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let update = world.update(position).unwrap();
            assert!(update.failed.is_empty(), "{:?}", update.failed);
            if world.cells().contains_key(&cell) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "Streaming timed out for {cell:?} at {position:?}, loaded {:?}, diagnostics {:?}",
                world.cells().keys().collect::<Vec<_>>(),
                world.diagnostics()
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let first = CellCoord { x: 0, z: 0 };
    let next = CellCoord { x: 1, z: 0 };
    wait_for(&mut world, [4., 4.], first);
    let loaded = world.snapshot().unwrap();
    let graph = Graph {
        nodes: vec![
            GraphNode {
                id: 1,
                kind: NodeKind::InteractObject(1),
            },
            GraphNode {
                id: 2,
                kind: NodeKind::Emit(42),
            },
            GraphNode {
                id: 3,
                kind: NodeKind::Tick,
            },
            GraphNode {
                id: 4,
                kind: NodeKind::Number(1.),
            },
            GraphNode {
                id: 5,
                kind: NodeKind::SetNumber(0),
            },
        ],
        exec: vec![
            ExecLink {
                from: 1,
                port: ExecPort::Next,
                to: 2,
            },
            ExecLink {
                from: 3,
                port: ExecPort::Next,
                to: 5,
            },
        ],
        data: vec![DataLink {
            from: 4,
            to: 5,
            input: 0,
        }],
    };
    let mut play =
        PlaySession::new_with_colliders(&loaded, [0.; 3], &loaded.box_colliders).unwrap();
    play.attach_graph(&graph).unwrap();
    use gana_runtime::{
        BehaviorDocument, BehaviorMachineDocument, BehaviorNode, BehaviorTransition,
        GraphBehaviorBindings, GraphComparison, MachineDocumentState, SceneBehaviorDocument,
        SimulationLodConfig, TimedBehaviorActions,
    };
    let states = ["patrol", "investigate"]
        .into_iter()
        .map(|name| MachineDocumentState {
            name: name.into(),
            behavior: BehaviorDocument::new(vec![BehaviorNode::Action(name.into())]).unwrap(),
        })
        .collect();
    let machine = BehaviorMachineDocument::new(
        states,
        vec![BehaviorTransition {
            from: 0,
            to: 1,
            condition: "ready".into(),
            invert: false,
        }],
        0,
    )
    .unwrap();
    let mut behaviors = SceneBehaviorDocument::default();
    behaviors.set(1, machine).unwrap();
    play.attach_scene_behaviors(&behaviors, SimulationLodConfig::default(), 64)
        .unwrap();
    let mut bindings = GraphBehaviorBindings::default();
    bindings
        .bind_condition("ready", 0, GraphComparison::Greater, 0.5)
        .unwrap();
    let runtime = play.scene_behaviors_mut().unwrap();
    runtime.bind_graph(1, bindings).unwrap();
    let mut timed = TimedBehaviorActions::default();
    timed.set_duration("investigate", 0.1).unwrap();
    runtime.set_timed_actions(Some(timed));
    play.set_view_direction(0., 0.).unwrap();
    play.input().bind(69, Action::Interact);
    play.input().set_key(69, true);

    // The harness coordinates navigation and animation explicitly.
    let mesh = NavMesh::new(
        vec![[0., 0., 0.], [8., 0., 0.], [8., 0., 8.], [0., 0., 8.]],
        vec![vec![0, 1, 2, 3]],
    )
    .unwrap();
    let obstacles = NavObstacles::new(&mesh);
    let mut agent = NavAgent::new(&obstacles, [1., 0., 1.], 3., 0.5).unwrap();
    agent.set_target([3., 0., 1.], &obstacles).unwrap();
    let track = AnimationTrack::new(
        0,
        TrackProperty::Translation,
        Interpolation::Linear,
        vec![
            Keyframe::new(0., [0.; 4]),
            Keyframe::new(1., [1., 0., 0., 0.]),
        ],
    )
    .unwrap();
    let clip = AnimationClip::new("walk".into(), 1, vec![track]).unwrap();
    let mut animation = AnimationMachine::new(
        vec![clip],
        vec![
            AnimationState {
                name: "idle".into(),
                clip: 0,
                speed: 0.,
                mode: PlaybackMode::Loop,
            },
            AnimationState {
                name: "walk".into(),
                clip: 0,
                speed: 1.,
                mode: PlaybackMode::Loop,
            },
        ],
        vec![Transition {
            from: 0,
            to: 1,
            conditions: vec![Condition::Trigger("move".into())],
            fade_seconds: 0.1,
        }],
        0,
    )
    .unwrap();
    animation.trigger("move".into());
    let mut signals = Vec::new();
    let mut triggers = Vec::new();
    for _ in 0..60 {
        agent.advance(1. / 60., &obstacles).unwrap();
        animation.advance(1. / 60.).unwrap();
        play.advance(1. / 60.).unwrap();
        assert_eq!(play.graph_state().unwrap().number(0), Some(1.));
        signals.extend(play.drain_graph_signals());
        triggers.extend(play.drain_trigger_events());
        play.input().set_key(69, false);
    }
    let runtime = play.scene_behaviors_mut().unwrap();
    let events: Vec<_> = runtime.mailbox_mut().drain_events().collect();
    assert!(events.iter().any(|event| matches!(event,
        gana_runtime::BehaviorActionEvent::Started { entity: 1, name } if name == "investigate")));
    assert_eq!(agent.state(), NavAgentState::Arrived);
    assert!((agent.position()[0] - 3.).abs() < 0.001);
    assert_eq!(animation.current_state(), "walk");
    assert_eq!(signals, vec![42]);
    assert_eq!(
        triggers,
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
    wait_for(&mut world, [12., 1.], next);
    assert!(!world.cells().contains_key(&first));
    assert!(world.snapshot().unwrap().objects.iter().any(|o| o.id == 4));
    wait_for(&mut world, [4., 4.], first);
    assert!(world.snapshot().unwrap().objects.iter().any(|o| o.id == 1));
    world.shutdown().unwrap();
}
