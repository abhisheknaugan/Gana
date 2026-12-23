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
        _: &str,
        target: Option<PerceptionContact>,
        elapsed: f64,
    ) -> BehaviorStatus {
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
