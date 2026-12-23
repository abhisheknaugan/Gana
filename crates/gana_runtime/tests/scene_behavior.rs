use gana_core::{Scene, SceneObject, Transform};
use gana_runtime::{
    BehaviorActionEvent, BehaviorDocument, BehaviorMachineDocument, BehaviorNode, BehaviorStatus,
    BehaviorTransition, DataLink, ExecLink, ExecPort, Graph, GraphBehaviorBindings,
    GraphComparison, GraphEvent, GraphNode, GraphState, MachineDocumentState, NodeKind,
    SceneBehaviorDocument, SceneBehaviorMailbox, SimulationLodConfig,
};

#[test]
fn authored_scene_actions_start_cancel_and_complete() {
    let mut scene = Scene::default();
    scene.objects.push(SceneObject {
        id: 7,
        parent: None,
        mesh: None,
        material: None,
        name: "Actor".into(),
        transform: Transform::default(),
    });
    let states = ["patrol", "investigate"]
        .into_iter()
        .map(|name| MachineDocumentState {
            name: name.into(),
            behavior: BehaviorDocument::new(vec![BehaviorNode::Action(name.into())]).unwrap(),
        })
        .collect();
    let machine = BehaviorMachineDocument::new(
        states,
        vec![
            BehaviorTransition {
                from: 0,
                to: 1,
                condition: "alert".into(),
                invert: false,
            },
            BehaviorTransition {
                from: 1,
                to: 0,
                condition: "alert".into(),
                invert: true,
            },
        ],
        0,
    )
    .unwrap();
    let mut document = SceneBehaviorDocument::default();
    document.set(7, machine).unwrap();
    let loaded = SceneBehaviorDocument::decode(&document.encode().unwrap()).unwrap();
    let mut runtime = loaded
        .instantiate(&scene, SimulationLodConfig::default(), 1. / 60.)
        .unwrap();
    let mut mailbox = SceneBehaviorMailbox::new(16).unwrap();
    runtime.tick(&scene, [0., 0.], &mut mailbox).unwrap();
    assert_eq!(
        mailbox.drain_events().collect::<Vec<_>>(),
        [BehaviorActionEvent::Started {
            entity: 7,
            name: "patrol".into()
        }]
    );
    let graph = Graph {
        nodes: vec![
            GraphNode {
                id: 1,
                kind: NodeKind::Tick,
            },
            GraphNode {
                id: 2,
                kind: NodeKind::Number(1.),
            },
            GraphNode {
                id: 3,
                kind: NodeKind::SetNumber(0),
            },
        ],
        exec: vec![ExecLink {
            from: 1,
            port: ExecPort::Next,
            to: 3,
        }],
        data: vec![DataLink {
            from: 2,
            to: 3,
            input: 0,
        }],
    }
    .compile()
    .unwrap();
    let mut graph_state = GraphState::default();
    let mut bindings = GraphBehaviorBindings::default();
    bindings
        .bind_condition("alert", 0, GraphComparison::Greater, 0.5)
        .unwrap();
    graph.run(GraphEvent::Tick, &mut graph_state).unwrap();
    mailbox.sync_graph(7, &bindings, &graph_state).unwrap();
    let steps = runtime.tick(&scene, [0., 0.], &mut mailbox).unwrap();
    assert_eq!(steps[0].1.transition, Some((0, 1)));
    assert_eq!(
        mailbox.drain_events().collect::<Vec<_>>(),
        [
            BehaviorActionEvent::Cancelled {
                entity: 7,
                name: "patrol".into()
            },
            BehaviorActionEvent::Started {
                entity: 7,
                name: "investigate".into()
            },
        ]
    );
    mailbox
        .finish_action(7, "investigate", BehaviorStatus::Success)
        .unwrap();
    let steps = runtime.tick(&scene, [0., 0.], &mut mailbox).unwrap();
    assert_eq!(steps[0].1.status, BehaviorStatus::Success);
    assert_eq!(mailbox.active_actions().count(), 0);
    assert!(runtime.remove(7, &mut mailbox));
    mailbox.remove_entity(7);
}

#[test]
fn play_session_ticks_behaviors_and_cancels_on_detach() {
    use gana_runtime::PlaySession;
    let mut scene = Scene::default();
    scene.objects.push(SceneObject {
        id: 7,
        parent: None,
        mesh: None,
        material: None,
        name: "Actor".into(),
        transform: Transform::default(),
    });
    let machine = BehaviorMachineDocument::new(
        vec![MachineDocumentState {
            name: "idle".into(),
            behavior: BehaviorDocument::new(vec![BehaviorNode::Action("wait".into())]).unwrap(),
        }],
        vec![],
        0,
    )
    .unwrap();
    let mut document = SceneBehaviorDocument::default();
    document.set(7, machine).unwrap();
    let mut play = PlaySession::new(&scene, [0.; 3]).unwrap();
    play.attach_scene_behaviors(&document, SimulationLodConfig::default(), 16)
        .unwrap();
    assert!(play
        .attach_scene_behaviors(&document, SimulationLodConfig::default(), 16)
        .is_err());
    let mut bindings = GraphBehaviorBindings::default();
    bindings
        .bind_condition("ready", 0, GraphComparison::Greater, 0.)
        .unwrap();
    play.scene_behaviors_mut()
        .unwrap()
        .bind_graph(7, bindings)
        .unwrap();
    let before = play.character().clone();
    assert!(play.advance(1. / 60.).is_err());
    assert_eq!(play.character(), &before);
    assert_eq!(play.water_seconds(), 0.);
    assert!(play.scene_behaviors_mut().unwrap().unbind_graph(7));
    play.set_paused(true);
    assert_eq!(play.advance(1.).unwrap().steps, 0);
    play.step_once().unwrap();
    let runtime = play.scene_behaviors_mut().unwrap();
    assert_eq!(
        runtime.mailbox_mut().drain_events().collect::<Vec<_>>(),
        [BehaviorActionEvent::Started {
            entity: 7,
            name: "wait".into()
        }]
    );
    let mut detached = play.detach_scene_behaviors().unwrap();
    assert!(play.scene_behaviors().is_none());
    assert_eq!(
        detached.mailbox_mut().drain_events().collect::<Vec<_>>(),
        [BehaviorActionEvent::Cancelled {
            entity: 7,
            name: "wait".into()
        }]
    );
    assert_eq!(detached.mailbox().active_actions().count(), 0);
}
