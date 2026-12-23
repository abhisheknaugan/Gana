use gana_core::{Scene, SceneObject, Transform};
use gana_runtime::{
    BehaviorActionEvent, BehaviorDocument, BehaviorMachineDocument, BehaviorNode, BehaviorStatus,
    BehaviorTransition, MachineDocumentState, SceneBehaviorDocument, SceneBehaviorMailbox,
    SimulationLodConfig,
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
    mailbox.set_condition(7, "alert", true).unwrap();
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
