use gana_runtime::{
    BehaviorNode, BehaviorStatus, BehaviorTree, ContactQuery, HearingSensor, NavAgent,
    NavAgentState, NavMesh, NavObstacles, PerceptionActions, PerceptionBehaviorContext,
    PerceptionBindings, PerceptionContact, PerceptionSnapshot, SenseTarget, SightSensor,
    SightSettings,
};

struct Follow<'a, 'mesh> {
    agent: NavAgent<'mesh>,
    obstacles: &'a NavObstacles<'mesh>,
    aborted: bool,
}

impl PerceptionActions for Follow<'_, '_> {
    fn action(
        &mut self,
        name: &str,
        target: Option<PerceptionContact>,
        elapsed: f64,
    ) -> BehaviorStatus {
        if name == "idle" {
            return BehaviorStatus::Running;
        }
        let Some(target) = target else {
            return BehaviorStatus::Failure;
        };
        self.agent
            .set_target_if_moved(target.position, 0.25, self.obstacles)
            .unwrap();
        match self.agent.advance(elapsed as f32, self.obstacles).unwrap() {
            NavAgentState::Moving => BehaviorStatus::Running,
            NavAgentState::Arrived => BehaviorStatus::Success,
            _ => BehaviorStatus::Failure,
        }
    }

    fn abort(&mut self, _: &str) {
        self.agent.stop();
        self.aborted = true;
    }
}

#[test]
fn visible_target_drives_navigation_and_loss_cancels_it() {
    let mesh = NavMesh::new(
        vec![[0., 0., 0.], [0., 0., 8.], [8., 0., 8.], [8., 0., 0.]],
        vec![vec![0, 1, 2, 3]],
    )
    .unwrap();
    let obstacles = NavObstacles::new(&mesh);
    let mut actions = Follow {
        agent: NavAgent::new(&obstacles, [1., 0., 1.], 2., 0.1).unwrap(),
        obstacles: &obstacles,
        aborted: false,
    };
    let mut sight = SightSensor::new(SightSettings {
        range: 10.,
        half_angle: 1.,
        memory_seconds: 2.,
    })
    .unwrap();
    let hearing = HearingSensor::new(1., 2.).unwrap();
    let mut bindings = PerceptionBindings::default();
    let query = ContactQuery {
        visible_only: true,
        ..Default::default()
    };
    bindings.bind_condition("visible", query).unwrap();
    bindings.bind_action("follow", query).unwrap();
    let mut tree = BehaviorTree::new(vec![
        BehaviorNode::ReactiveSequence(vec![1, 2]),
        BehaviorNode::Condition("visible".into()),
        BehaviorNode::Action("follow".into()),
    ])
    .unwrap();

    sight
        .update(
            [1., 0., 1.],
            [0., 0., 1.],
            0.,
            &[SenseTarget {
                id: 9,
                position: [1., 0., 5.],
            }],
            |_, _| true,
        )
        .unwrap();
    let snapshot = PerceptionSnapshot::new(&sight, &hearing);
    assert_eq!(
        tree.tick(
            0.5,
            &mut PerceptionBehaviorContext {
                snapshot: &snapshot,
                bindings: &bindings,
                actions: &mut actions,
            }
        )
        .unwrap(),
        BehaviorStatus::Running
    );
    assert!(actions.agent.position()[2] > 1.);

    sight
        .update([1., 0., 1.], [0., 0., 1.], 0.5, &[], |_, _| true)
        .unwrap();
    let snapshot = PerceptionSnapshot::new(&sight, &hearing);
    assert_eq!(
        tree.tick(
            0.5,
            &mut PerceptionBehaviorContext {
                snapshot: &snapshot,
                bindings: &bindings,
                actions: &mut actions,
            }
        )
        .unwrap(),
        BehaviorStatus::Failure
    );
    assert!(actions.aborted);
    assert_eq!(actions.agent.state(), NavAgentState::Idle);
}

#[test]
fn scripted_state_machine_restores_perception_driven_navigation() {
    use gana_runtime::{
        BehaviorMachine, BehaviorMachineCheckpoint, BehaviorMachineState, BehaviorTransition,
        DataLink, ExecLink, ExecPort, Graph, GraphBehaviorBindings, GraphBehaviorContext,
        GraphComparison, GraphEvent, GraphNode, GraphState, NodeKind,
    };
    let mesh = NavMesh::new(
        vec![[0., 0., 0.], [0., 0., 8.], [8., 0., 8.], [8., 0., 0.]],
        vec![vec![0, 1, 2, 3]],
    )
    .unwrap();
    let obstacles = NavObstacles::new(&mesh);
    let mut actions = Follow {
        agent: NavAgent::new(&obstacles, [1., 0., 1.], 2., 0.1).unwrap(),
        obstacles: &obstacles,
        aborted: false,
    };
    let mut sight = SightSensor::new(SightSettings {
        range: 10.,
        half_angle: 1.,
        memory_seconds: 2.,
    })
    .unwrap();
    let hearing = HearingSensor::new(1., 2.).unwrap();
    let mut perception = PerceptionBindings::default();
    let visible = ContactQuery {
        visible_only: true,
        ..Default::default()
    };
    perception.bind_condition("visible", visible).unwrap();
    perception.bind_action("follow", visible).unwrap();
    let mut graph_bindings = GraphBehaviorBindings::default();
    graph_bindings
        .bind_condition("alert", 0, GraphComparison::Greater, 0.5)
        .unwrap();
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
    let states = vec![
        BehaviorMachineState {
            name: "idle".into(),
            tree: BehaviorTree::new(vec![BehaviorNode::Action("idle".into())]).unwrap(),
        },
        BehaviorMachineState {
            name: "follow".into(),
            tree: BehaviorTree::new(vec![
                BehaviorNode::ReactiveSequence(vec![1, 2]),
                BehaviorNode::Condition("visible".into()),
                BehaviorNode::Action("follow".into()),
            ])
            .unwrap(),
        },
    ];
    let mut machine = BehaviorMachine::new(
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
    sight
        .update(
            [1., 0., 1.],
            [0., 0., 1.],
            0.,
            &[SenseTarget {
                id: 9,
                position: [1., 0., 5.],
            }],
            |_, _| true,
        )
        .unwrap();
    let snapshot = PerceptionSnapshot::new(&sight, &hearing);
    let mut context = PerceptionBehaviorContext {
        snapshot: &snapshot,
        bindings: &perception,
        actions: &mut actions,
    };
    assert_eq!(
        machine
            .tick(
                0.1,
                &mut GraphBehaviorContext {
                    graph: &graph_state,
                    bindings: &graph_bindings,
                    fallback: &mut context,
                }
            )
            .unwrap()
            .state,
        0
    );
    graph.run(GraphEvent::Tick, &mut graph_state).unwrap();
    assert_eq!(
        machine
            .tick(
                0.5,
                &mut GraphBehaviorContext {
                    graph: &graph_state,
                    bindings: &graph_bindings,
                    fallback: &mut context,
                }
            )
            .unwrap()
            .transition,
        Some((0, 1))
    );
    let saved = machine.checkpoint().unwrap().encode();
    let checkpoint = BehaviorMachineCheckpoint::decode(&saved).unwrap();
    assert!(actions.agent.position()[2] > 1.);
    sight
        .update([1., 0., 1.], [0., 0., 1.], 0.5, &[], |_, _| true)
        .unwrap();
    let lost = PerceptionSnapshot::new(&sight, &hearing);
    let mut context = PerceptionBehaviorContext {
        snapshot: &lost,
        bindings: &perception,
        actions: &mut actions,
    };
    assert_eq!(
        machine
            .tick(
                0.1,
                &mut GraphBehaviorContext {
                    graph: &graph_state,
                    bindings: &graph_bindings,
                    fallback: &mut context,
                }
            )
            .unwrap()
            .status,
        BehaviorStatus::Failure
    );
    machine.restore(&checkpoint, &mut context).unwrap();
    assert_eq!(machine.current(), 1);
    assert!(actions.aborted);
    assert_eq!(actions.agent.state(), NavAgentState::Idle);
}
