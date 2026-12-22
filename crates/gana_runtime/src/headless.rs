use crate::PlaySession;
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
    };
    for _ in 0..ticks {
        let plan = session.advance(1. / 60.)?;
        if plan.steps != 1 {
            return Err("Headless simulation did not advance exactly one tick".into());
        }
        report.graph_signals += session.drain_graph_signals().len() as u64;
        report.trigger_events += session.drain_trigger_events().len() as u64;
        report.cinematic_events += session.drain_cinematic_events().len() as u64;
        report.audio_interactions += session.drain_audio_interactions().len() as u64;
        session.drain_ui_events().for_each(drop);
    }
    report.final_position = session.character().position;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ExecLink, ExecPort, Graph, GraphNode, NodeKind};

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
}
