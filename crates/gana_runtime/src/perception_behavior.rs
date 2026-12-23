use crate::{BehaviorContext, BehaviorStatus, ContactQuery, PerceptionContact, PerceptionSnapshot};
use std::collections::BTreeMap;

/// Maps authored behavior names to validated perception filters.
#[derive(Default)]
pub struct PerceptionBindings {
    conditions: BTreeMap<String, ContactQuery>,
    actions: BTreeMap<String, ContactQuery>,
}

impl PerceptionBindings {
    fn bind(
        map: &mut BTreeMap<String, ContactQuery>,
        name: &str,
        query: ContactQuery,
    ) -> Result<(), String> {
        if name.trim().is_empty() || name.len() > 256 {
            return Err("Invalid perception binding name".into());
        }
        query.validate()?;
        map.insert(name.into(), query);
        Ok(())
    }

    pub fn bind_condition(&mut self, name: &str, query: ContactQuery) -> Result<(), String> {
        Self::bind(&mut self.conditions, name, query)
    }

    pub fn bind_action(&mut self, name: &str, query: ContactQuery) -> Result<(), String> {
        Self::bind(&mut self.actions, name, query)
    }
}

/// Gameplay supplies actions and owns movement and other side effects.
pub trait PerceptionActions {
    fn action(
        &mut self,
        name: &str,
        target: Option<PerceptionContact>,
        elapsed: f64,
    ) -> BehaviorStatus;
    fn abort(&mut self, _name: &str) {}
}

/// Runs a tree against one immutable perception snapshot.
pub struct PerceptionBehaviorContext<'a, A> {
    pub snapshot: &'a PerceptionSnapshot,
    pub bindings: &'a PerceptionBindings,
    pub actions: &'a mut A,
}

impl<A: PerceptionActions> BehaviorContext for PerceptionBehaviorContext<'_, A> {
    fn condition(&mut self, name: &str) -> bool {
        self.bindings
            .conditions
            .get(name)
            .and_then(|&query| self.snapshot.best(query).ok().flatten())
            .is_some()
    }

    fn action(&mut self, name: &str, elapsed: f64) -> BehaviorStatus {
        let target = self
            .bindings
            .actions
            .get(name)
            .and_then(|&query| self.snapshot.best(query).ok().flatten());
        self.actions.action(name, target, elapsed)
    }

    fn abort(&mut self, name: &str) {
        self.actions.abort(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BehaviorNode, BehaviorTree, HearingSensor, SenseTarget, SightSensor, SightSettings,
    };

    #[derive(Default)]
    struct Actions(Vec<u64>);
    impl PerceptionActions for Actions {
        fn action(&mut self, _: &str, target: Option<PerceptionContact>, _: f64) -> BehaviorStatus {
            if let Some(target) = target {
                self.0.push(target.id);
                BehaviorStatus::Success
            } else {
                BehaviorStatus::Failure
            }
        }
    }

    #[test]
    fn tree_uses_bound_snapshot_targets() {
        let mut sight = SightSensor::new(SightSettings {
            range: 10.,
            half_angle: 1.,
            memory_seconds: 2.,
        })
        .unwrap();
        let hearing = HearingSensor::new(1., 2.).unwrap();
        sight
            .update(
                [0.; 3],
                [0., 0., 1.],
                0.,
                &[SenseTarget {
                    id: 7,
                    position: [0., 0., 3.],
                }],
                |_, _| true,
            )
            .unwrap();
        let snapshot = PerceptionSnapshot::new(&sight, &hearing);
        let mut bindings = PerceptionBindings::default();
        let query = ContactQuery {
            visible_only: true,
            ..Default::default()
        };
        bindings.bind_condition("sees", query).unwrap();
        bindings.bind_action("follow", query).unwrap();
        assert!(bindings.bind_action("", query).is_err());
        assert!(bindings
            .bind_condition(
                "bad",
                ContactQuery {
                    min_confidence: f64::NAN,
                    ..query
                }
            )
            .is_err());
        let mut tree = BehaviorTree::new(vec![
            BehaviorNode::Sequence(vec![1, 2]),
            BehaviorNode::Condition("sees".into()),
            BehaviorNode::Action("follow".into()),
        ])
        .unwrap();
        let mut actions = Actions::default();
        let mut context = PerceptionBehaviorContext {
            snapshot: &snapshot,
            bindings: &bindings,
            actions: &mut actions,
        };
        assert_eq!(
            tree.tick(0.1, &mut context).unwrap(),
            BehaviorStatus::Success
        );
        assert_eq!(actions.0, vec![7]);
    }
}
