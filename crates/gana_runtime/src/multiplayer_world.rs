use crate::{
    BoxCollider, Character, CollisionWorld, InputInbox, NetworkInput, PlaySession, PlayerCommand,
    PlayerId, PlayerSnapshot, PlayerState,
};
use gana_core::Scene;
use std::collections::BTreeMap;

const MAX_PLAYERS: usize = 1024;

#[derive(Clone)]
struct Player {
    character: Character,
    input: InputInbox,
    view: Option<[f32; 2]>,
}

/// One shared scene simulation with separately controlled characters.
/// Character-to-character collision is optional.
pub struct MultiplayerWorld {
    session: PlaySession,
    players: BTreeMap<PlayerId, Player>,
    tick: u64,
    input_timeout: u32,
    player_collisions: bool,
}

pub struct WorldStep {
    pub tick: u64,
    pub players: Vec<(PlayerId, PlayerSnapshot)>,
    pub interacting_players: Vec<PlayerId>,
    pub graph_signals: Vec<u32>,
    pub triggers: Vec<crate::TriggerEvent>,
    pub cinematic_events: Vec<crate::TimelineEvent>,
    pub audio_interactions: Vec<u64>,
}

impl MultiplayerWorld {
    pub fn new(
        scene: &Scene,
        colliders: &[BoxCollider],
        input_timeout: u32,
    ) -> Result<Self, String> {
        InputInbox::new(input_timeout)?;
        Ok(Self {
            session: PlaySession::new_with_colliders(scene, [0.; 3], colliders)?,
            players: BTreeMap::new(),
            tick: 0,
            input_timeout,
            player_collisions: false,
        })
    }
    pub fn join(&mut self, id: PlayerId, spawn: [f32; 3]) -> Result<(), String> {
        crate::PlayerSnapshot::validate_position(spawn)?;
        if id.0 == 0 || self.players.contains_key(&id) || self.players.len() >= MAX_PLAYERS {
            return Err("Invalid or duplicate world player".into());
        }
        self.players.insert(
            id,
            Player {
                character: Character::new(spawn)?,
                input: InputInbox::new(self.input_timeout)?,
                view: None,
            },
        );
        Ok(())
    }
    pub fn leave(&mut self, id: PlayerId) -> bool {
        self.players.remove(&id).is_some()
    }
    /// Clear held inputs and sequence history when a connection is lost.
    /// The character remains in the world during the reconnect grace period.
    pub fn reset_player_input(&mut self, id: PlayerId) -> Result<(), String> {
        let player = self.players.get_mut(&id).ok_or("Unknown world player")?;
        player.input = InputInbox::new(self.input_timeout)?;
        player.view = None;
        Ok(())
    }

    /// Move a player to a server-chosen spawn. Clear motion and queued inputs
    /// while retaining sequence history and the character configuration.
    pub fn respawn(&mut self, id: PlayerId, position: [f32; 3]) -> Result<(), String> {
        crate::PlayerSnapshot::validate_position(position)?;
        let player = self.players.get_mut(&id).ok_or("Unknown world player")?;
        player.character.position = position;
        player.character.vertical_velocity = 0.;
        player.character.grounded = false;
        player.input.clear_pending();
        player.view = None;
        Ok(())
    }
    /// Enable character boxes as start-of-tick collision blockers.
    pub fn set_player_collisions(&mut self, enabled: bool) {
        self.player_collisions = enabled;
    }
    pub fn receive(&mut self, id: PlayerId, input: NetworkInput) -> Result<bool, String> {
        self.players
            .get_mut(&id)
            .ok_or("Unknown world player")?
            .input
            .receive(input)
    }
    pub fn player(&self, id: PlayerId) -> Option<&Character> {
        self.players.get(&id).map(|p| &p.character)
    }

    /// Apply a view only when its associated input is newer.
    pub fn receive_command(
        &mut self,
        id: PlayerId,
        command: PlayerCommand,
    ) -> Result<bool, String> {
        command.encode()?;
        let player = self.players.get_mut(&id).ok_or("Unknown world player")?;
        let accepted = player.input.receive(command.input)?;
        if accepted {
            player.view = Some([command.yaw, command.pitch]);
        }
        Ok(accepted)
    }

    /// Set the server-validated view used for this player's interaction rays.
    pub fn set_view_direction(&mut self, id: PlayerId, yaw: f32, pitch: f32) -> Result<(), String> {
        if !yaw.is_finite() || !pitch.is_finite() || pitch.abs() > std::f32::consts::FRAC_PI_2 {
            return Err("Invalid player view direction".into());
        }
        self.players
            .get_mut(&id)
            .ok_or("Unknown world player")?
            .view = Some([yaw, pitch]);
        Ok(())
    }

    /// Step characters against the start-of-tick scene, then advance the
    /// shared scene once. Inputs are committed only after simulation succeeds.
    pub fn tick(&mut self) -> Result<WorldStep, String> {
        let tick = self.tick.checked_add(1).ok_or("World tick exhausted")?;
        let mut players = self.players.clone();
        let mut snapshots = Vec::with_capacity(players.len());
        let mut interacting_players = Vec::new();
        let mut targets = Vec::new();
        let dynamic_queries = self.session.world_dynamic_queries();
        let player_queries = self.player_collisions.then(|| {
            CollisionWorld::player_queries(
                self.players
                    .iter()
                    .map(|(id, player)| (id.0, &player.character)),
            )
        });
        for (&id, player) in &mut players {
            let input = player.input.tick();
            if input.interact_pressed {
                interacting_players.push(id);
                let target = match player.view {
                    Some([yaw, pitch]) => self.session.interaction_target_direction(
                        player.character.position,
                        yaw,
                        pitch,
                    )?,
                    None => None,
                };
                targets.push(target);
            }
            self.session.step_world_character(
                &mut player.character,
                input,
                dynamic_queries.as_ref(),
                player_queries.as_ref().map(|world| (world, id.0)),
            )?;
            let state = PlayerState {
                tick,
                processed_input: player.input.processed_sequence(),
                character: player.character.clone(),
            };
            snapshots.push((id, PlayerSnapshot::from(&state)));
        }
        self.session.advance_world_tick(&targets)?;
        self.players = players;
        self.tick = tick;
        Ok(WorldStep {
            tick,
            players: snapshots,
            interacting_players,
            graph_signals: self.session.drain_graph_signals(),
            triggers: self.session.drain_trigger_events(),
            cinematic_events: self.session.drain_cinematic_events(),
            audio_interactions: self.session.drain_audio_interactions(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ExecLink, ExecPort, Graph, GraphNode, InputFrame, NodeKind};

    #[test]
    fn respawn_clears_pending_input_and_keeps_replay_protection() {
        let mut world = MultiplayerWorld::new(&Scene::default(), &[], 3).unwrap();
        let id = PlayerId(1);
        world.join(id, [0.; 3]).unwrap();
        let input = NetworkInput {
            sequence: 1,
            frame: InputFrame {
                movement: [1., 0.],
                interact_pressed: true,
                ..Default::default()
            },
        };
        assert!(world.receive(id, input).unwrap());
        assert!(world.respawn(id, [f32::NAN, 0., 0.]).is_err());
        assert!(world.respawn(id, [1e30, 0., 0.]).is_err());
        assert!(world.join(PlayerId(2), [1e30, 0., 0.]).is_err());
        assert_eq!(world.player(id).unwrap().position, [0.; 3]);
        world.respawn(id, [10., 2., 0.]).unwrap();
        assert!(!world.receive(id, input).unwrap());
        let step = world.tick().unwrap();
        assert!(step.interacting_players.is_empty());
        assert_eq!(step.players[0].1.processed_input, 1);
        assert_eq!(world.player(id).unwrap().position[0], 10.);
        assert!(world
            .receive(
                id,
                NetworkInput {
                    sequence: 2,
                    ..input
                }
            )
            .unwrap());
        world.tick().unwrap();
        assert!(world.player(id).unwrap().position[0] > 10.);
        assert!(world.respawn(PlayerId(2), [0.; 3]).is_err());
    }

    #[test]
    fn shared_world_steps_once_for_multiple_players() {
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
        let mut world = MultiplayerWorld::new(&scene, &[], 2).unwrap();
        world.join(PlayerId(1), [0.; 3]).unwrap();
        world.join(PlayerId(2), [10., 0., 0.]).unwrap();
        assert!(world.join(PlayerId(1), [0.; 3]).is_err());
        world
            .receive(
                PlayerId(1),
                NetworkInput {
                    sequence: 1,
                    frame: InputFrame {
                        movement: [1., 0.],
                        ..Default::default()
                    },
                },
            )
            .unwrap();
        let step = world.tick().unwrap();
        assert_eq!(step.graph_signals, [7]);
        assert_eq!(step.players.len(), 2);
        assert_eq!(step.players[0].1.processed_input, 1);
        assert_eq!(step.players[1].1.processed_input, 0);
        assert!(step.players[0].1.position[0] > 0.);
        assert_eq!(step.players[1].1.position[0], 10.);
        assert!(world.leave(PlayerId(2)));
        assert!(world
            .receive(
                PlayerId(2),
                NetworkInput {
                    sequence: 1,
                    frame: InputFrame::default()
                }
            )
            .is_err());
        assert_eq!(world.tick().unwrap().players.len(), 1);
    }

    #[test]
    fn shared_interactions_dispatch_once_per_player_press() {
        let graph = Graph {
            nodes: vec![
                GraphNode {
                    id: 1,
                    kind: NodeKind::Interact,
                },
                GraphNode {
                    id: 2,
                    kind: NodeKind::Emit(9),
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
        let mut world = MultiplayerWorld::new(&scene, &[], 2).unwrap();
        for id in [PlayerId(2), PlayerId(1)] {
            world.join(id, [0.; 3]).unwrap();
            world
                .receive(
                    id,
                    NetworkInput {
                        sequence: 1,
                        frame: InputFrame {
                            interact_pressed: true,
                            ..Default::default()
                        },
                    },
                )
                .unwrap();
        }
        let step = world.tick().unwrap();
        assert_eq!(step.interacting_players, [PlayerId(1), PlayerId(2)]);
        assert_eq!(step.graph_signals, [9, 9]);
        assert!(world.tick().unwrap().graph_signals.is_empty());
    }

    #[test]
    fn shared_view_rays_trigger_only_visible_in_reach_objects_and_audio() {
        use gana_core::{
            AudioClip, AudioEmitter, AudioStart, SceneAudioClip, SceneObject, Transform,
        };
        let graph = Graph {
            nodes: vec![
                GraphNode {
                    id: 1,
                    kind: NodeKind::InteractObject(1),
                },
                GraphNode {
                    id: 2,
                    kind: NodeKind::Emit(5),
                },
            ],
            exec: vec![ExecLink {
                from: 1,
                port: ExecPort::Next,
                to: 2,
            }],
            data: vec![],
        };
        let collider = BoxCollider {
            object: 1,
            half_extents: [0.5; 3],
            trigger: false,
            body: None,
        };
        let scene = Scene {
            objects: vec![SceneObject {
                id: 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Speaker".into(),
                transform: Transform {
                    position: [0., 1.6, 2.],
                    ..Default::default()
                },
            }],
            box_colliders: vec![collider],
            audio_clips: vec![SceneAudioClip {
                id: 2,
                clip: AudioClip::new(8_000, 1, vec![0.5]).unwrap(),
            }],
            audio_emitters: vec![AudioEmitter {
                object: 1,
                clip: 2,
                start: AudioStart::Interact,
                ..Default::default()
            }],
            visual_graph: Some(graph.encode().unwrap()),
            ..Default::default()
        };
        let mut world = MultiplayerWorld::new(&scene, &scene.box_colliders, 2).unwrap();
        for id in [PlayerId(1), PlayerId(2)] {
            world.join(id, [0.; 3]).unwrap();
            world
                .receive(
                    id,
                    NetworkInput {
                        sequence: 1,
                        frame: InputFrame {
                            interact_pressed: true,
                            ..Default::default()
                        },
                    },
                )
                .unwrap();
        }
        world.set_view_direction(PlayerId(1), 0., 0.).unwrap();
        world
            .set_view_direction(PlayerId(2), std::f32::consts::PI, 0.)
            .unwrap();
        assert!(!world
            .receive_command(
                PlayerId(1),
                PlayerCommand {
                    input: NetworkInput {
                        sequence: 1,
                        frame: InputFrame::default()
                    },
                    yaw: std::f32::consts::PI,
                    pitch: 0.,
                }
            )
            .unwrap());
        assert_eq!(world.players[&PlayerId(1)].view, Some([0., 0.]));
        let command = PlayerCommand {
            input: NetworkInput {
                sequence: 2,
                frame: InputFrame {
                    interact_pressed: true,
                    ..Default::default()
                },
            },
            yaw: 0.,
            pitch: 0.,
        };
        assert!(world
            .receive_command(
                PlayerId(1),
                PlayerCommand::decode(&command.encode().unwrap()).unwrap()
            )
            .unwrap());
        assert!(world.set_view_direction(PlayerId(1), f32::NAN, 0.).is_err());
        let step = world.tick().unwrap();
        assert_eq!(step.graph_signals, [5]);
        assert_eq!(step.audio_interactions, [1]);
    }

    #[test]
    fn many_players_remain_deterministic_across_worlds() {
        let scene = Scene::default();
        let mut a = MultiplayerWorld::new(&scene, &[], 3).unwrap();
        let mut b = MultiplayerWorld::new(&scene, &[], 3).unwrap();
        for i in 1..=64 {
            let spawn = [i as f32 * 2., 0., 0.];
            a.join(PlayerId(i), spawn).unwrap();
            b.join(PlayerId(i), spawn).unwrap();
        }
        for tick in 1..=120 {
            for i in 1..=64 {
                let input = NetworkInput {
                    sequence: tick,
                    frame: InputFrame {
                        movement: [if i % 2 == 0 { 1. } else { -1. }, 0.],
                        jump_pressed: tick == 30,
                        interact_pressed: false,
                    },
                };
                a.receive(PlayerId(i), input).unwrap();
                b.receive(PlayerId(i), input).unwrap();
            }
            let left = a.tick().unwrap();
            let right = b.tick().unwrap();
            assert_eq!(left.players, right.players);
        }
    }

    #[test]
    fn optional_player_boxes_block_character_movement() {
        let mut world = MultiplayerWorld::new(&Scene::default(), &[], 3).unwrap();
        world.set_player_collisions(true);
        world.join(PlayerId(1), [0.; 3]).unwrap();
        world.join(PlayerId(2), [1., 0., 0.]).unwrap();
        for sequence in 1..=30 {
            world
                .receive(
                    PlayerId(1),
                    NetworkInput {
                        sequence,
                        frame: InputFrame {
                            movement: [1., 0.],
                            ..Default::default()
                        },
                    },
                )
                .unwrap();
            world.tick().unwrap();
        }
        assert!((0.49..=0.501).contains(&world.player(PlayerId(1)).unwrap().position[0]));
        assert_eq!(world.player(PlayerId(2)).unwrap().position[0], 1.);
    }

    #[test]
    fn shared_dynamic_boxes_block_each_player_before_scene_advances() {
        use gana_core::{BoxBody, SceneObject, Transform};
        let collider = BoxCollider {
            object: 9,
            half_extents: [0.1, 0.5, 0.5],
            trigger: false,
            body: Some(BoxBody::default()),
        };
        let scene = Scene {
            objects: vec![SceneObject {
                id: 9,
                parent: None,
                mesh: None,
                material: None,
                name: "Moving box".into(),
                transform: Transform {
                    position: [0.4, 0.8, 0.],
                    ..Default::default()
                },
            }],
            box_colliders: vec![collider],
            ..Default::default()
        };
        let mut world = MultiplayerWorld::new(&scene, &[collider], 3).unwrap();
        for id in [PlayerId(1), PlayerId(2)] {
            world.join(id, [0.; 3]).unwrap();
            world
                .receive(
                    id,
                    NetworkInput {
                        sequence: 1,
                        frame: InputFrame {
                            movement: [1., 0.],
                            ..Default::default()
                        },
                    },
                )
                .unwrap();
        }
        world.tick().unwrap();
        for id in [PlayerId(1), PlayerId(2)] {
            assert!((0.04..0.051).contains(&world.player(id).unwrap().position[0]));
        }
        let y = world.session.scene().objects[0].transform.position[1];
        assert!(y < 0.8);
    }
}
