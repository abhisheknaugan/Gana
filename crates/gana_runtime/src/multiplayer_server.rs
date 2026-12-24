use crate::{
    BoxCollider, ConnectionKey, Delivery, GeneratedPlayerCommand, MultiplayerWorld, PlayerCommand,
    PlayerId, PlayerRespawnEvent, PlayerSnapshot, RemotePlayerBatch, RemotePlayerSample,
    RemoteRosterEvent, ServerPeers, SessionEvent, SessionSettings, WorldStep, MAX_REMOTE_SAMPLES,
};
use gana_core::Scene;
use std::{
    collections::{BTreeMap, BTreeSet},
    net::SocketAddr,
};

#[derive(Default)]
pub struct MultiplayerPoll {
    pub events: Vec<SessionEvent>,
    pub rejected_commands: usize,
    pub rejected_packets: usize,
}

pub struct MultiplayerTick {
    pub world: WorldStep,
    pub dropped_snapshots: usize,
    pub pending_respawn_notices: usize,
}

pub struct ServerAdvance {
    pub plan: crate::StepPlan,
    pub ticks: Vec<MultiplayerTick>,
}

/// Bounded 60 Hz scheduling for a shared server. Poll networking separately.
pub struct MultiplayerRunner {
    server: MultiplayerServer,
    clock: crate::FixedClock,
}

impl MultiplayerRunner {
    pub fn new(server: MultiplayerServer, max_catchup: u32) -> Result<Self, String> {
        Ok(Self {
            server,
            clock: crate::FixedClock::new(60., max_catchup)?,
        })
    }

    pub fn server_mut(&mut self) -> &mut MultiplayerServer {
        &mut self.server
    }

    /// Advance bounded fixed ticks and return their events and delivery results.
    pub fn advance(&mut self, elapsed: f64) -> Result<ServerAdvance, String> {
        let plan = self.clock.advance(elapsed)?;
        let mut ticks = Vec::with_capacity(plan.steps as usize);
        for _ in 0..plan.steps {
            ticks.push(self.server.tick()?);
        }
        Ok(ServerAdvance { plan, ticks })
    }
}

#[derive(Default)]
pub struct RemoteDelivery {
    pub queued_batches: usize,
    pub dropped_batches: usize,
    pub pending_roster_events: usize,
}

/// Coordinates externally authenticated UDP peers with a shared world.
/// The caller supplies authentication and schedules poll and fixed ticks.
pub struct MultiplayerServer {
    peers: ServerPeers,
    world: MultiplayerWorld,
    connections: BTreeMap<PlayerId, ConnectionKey>,
    latest: BTreeMap<PlayerId, PlayerSnapshot>,
    rosters: BTreeMap<PlayerId, BTreeSet<PlayerId>>,
    respawns: BTreeSet<PlayerId>,
    respawn_notices: BTreeMap<(PlayerId, PlayerId), PlayerRespawnEvent>,
    input_generations: BTreeMap<PlayerId, u64>,
    sync_generations: BTreeSet<PlayerId>,
}
impl MultiplayerServer {
    pub fn bind(
        address: SocketAddr,
        scene: &Scene,
        colliders: &[BoxCollider],
        settings: SessionSettings,
        input_timeout: u32,
    ) -> Result<Self, String> {
        Ok(Self {
            peers: ServerPeers::bind(address, settings)?,
            world: MultiplayerWorld::new(scene, colliders, input_timeout)?,
            connections: BTreeMap::new(),
            latest: BTreeMap::new(),
            rosters: BTreeMap::new(),
            respawns: BTreeSet::new(),
            respawn_notices: BTreeMap::new(),
            input_generations: BTreeMap::new(),
            sync_generations: BTreeSet::new(),
        })
    }
    pub fn local_addr(&self) -> Result<SocketAddr, String> {
        self.peers.local_addr()
    }

    /// Return counters for a connected player, including RTT when measured.
    pub fn peer_stats(&self, player: PlayerId) -> Result<crate::NetworkStats, String> {
        let key = *self
            .connections
            .get(&player)
            .ok_or("Player not connected")?;
        self.peers.peer_stats(key)
    }

    /// Remove a connected player immediately, for example after a verified logout.
    pub fn remove_player(&mut self, player: PlayerId) -> Result<SessionEvent, String> {
        let key = *self
            .connections
            .get(&player)
            .ok_or("Player not connected")?;
        let event = self.peers.leave(key)?;
        self.connections.remove(&player);
        self.latest.remove(&player);
        self.rosters.remove(&player);
        self.world.leave(player);
        self.forget_respawn(player);
        Ok(event)
    }

    fn forget_respawn(&mut self, player: PlayerId) {
        self.respawns.remove(&player);
        self.input_generations.remove(&player);
        self.sync_generations.remove(&player);
        self.respawn_notices
            .retain(|(recipient, target), _| *recipient != player && *target != player);
    }

    /// Enable start-of-tick character collision boxes in the shared world.
    pub fn set_player_collisions(&mut self, enabled: bool) {
        self.world.set_player_collisions(enabled);
    }

    /// Respawn in the authoritative world. Reliable notices are queued after
    /// the next tick for the player and currently interested peers.
    pub fn respawn_player(&mut self, player: PlayerId, position: [f32; 3]) -> Result<(), String> {
        let generation = self
            .input_generations
            .get(&player)
            .ok_or("Unknown world player")?
            .checked_add(1)
            .ok_or("Input generation exhausted")?;
        self.world.respawn(player, position)?;
        self.input_generations.insert(player, generation);
        self.latest.remove(&player);
        self.respawns.insert(player);
        Ok(())
    }

    fn flush_respawn_notices(&mut self) -> Result<(), String> {
        let mut delivered = Vec::new();
        for (&(recipient, player), event) in &self.respawn_notices {
            let key = self.connections.get(&recipient).copied();
            let interested = recipient == player
                || self
                    .rosters
                    .get(&recipient)
                    .is_some_and(|r| r.contains(&player));
            let Some(key) = key.filter(|_| interested) else {
                delivered.push((recipient, player));
                continue;
            };
            let event = PlayerRespawnEvent {
                owner: recipient == player,
                ..*event
            };
            if self.peers.queue_reliable(key, &event.encode()?).is_ok() {
                delivered.push((recipient, player));
            }
        }
        for key in delivered {
            self.respawn_notices.remove(&key);
        }
        Ok(())
    }

    /// Call after authenticating the identity and verifying the address.
    pub fn admit_authenticated(
        &mut self,
        identity: u64,
        address: SocketAddr,
        session: u64,
        spawn: [f32; 3],
        now: f64,
    ) -> Result<SessionEvent, String> {
        PlayerSnapshot::validate_position(spawn)?;
        let event = self
            .peers
            .admit_authenticated(identity, address, session, now)?;
        let key = match event {
            SessionEvent::Joined(key) => {
                self.world.join(key.player, spawn)?;
                self.input_generations.insert(key.player, 0);
                key
            }
            SessionEvent::Reconnected(key) => {
                if self
                    .input_generations
                    .get(&key.player)
                    .is_some_and(|&generation| generation > 0)
                {
                    self.sync_generations.insert(key.player);
                }
                key
            }
            _ => unreachable!(),
        };
        self.connections.insert(key.player, key);
        self.rosters.insert(key.player, BTreeSet::new());
        Ok(event)
    }

    /// Route validated commands and process connection expiry.
    pub fn poll(&mut self, now: f64) -> Result<MultiplayerPoll, String> {
        let poll = self.peers.poll(now)?;
        let mut rejected_commands = 0;
        for event in &poll.events {
            match *event {
                SessionEvent::Disconnected(id) => {
                    self.connections.remove(&id);
                    self.rosters.remove(&id);
                    self.latest.remove(&id);
                    self.world.reset_player_input(id)?;
                }
                SessionEvent::Left(id) => {
                    self.connections.remove(&id);
                    self.rosters.remove(&id);
                    self.latest.remove(&id);
                    self.world.leave(id);
                    self.forget_respawn(id);
                }
                _ => {}
            }
        }
        for (key, delivery) in poll.messages {
            if self.connections.get(&key.player) != Some(&key) {
                rejected_commands += 1;
                continue;
            }
            let data = match delivery {
                Delivery::Reliable(data) | Delivery::Unreliable(data) => data,
            };
            let command = if data.starts_with(b"GPC2") {
                GeneratedPlayerCommand::decode(&data)
                    .map(|command| (command.generation, command.command))
            } else {
                PlayerCommand::decode(&data).map(|command| (0, command))
            };
            if command
                .and_then(|(generation, command)| {
                    if self.input_generations.get(&key.player) != Some(&generation) {
                        return Err("Stale input generation".into());
                    }
                    self.world.receive_command(key.player, command)
                })
                .is_err()
            {
                rejected_commands += 1;
            }
        }
        Ok(MultiplayerPoll {
            events: poll.events,
            rejected_commands,
            rejected_packets: poll.rejected_packets,
        })
    }

    /// Advance exactly one server tick and enqueue each player's own snapshot.
    pub fn tick(&mut self) -> Result<MultiplayerTick, String> {
        let world = self.world.tick()?;
        self.latest = world.players.iter().copied().collect();
        for player in std::mem::take(&mut self.respawns) {
            if let Some(&snapshot) = self.latest.get(&player) {
                let event = PlayerRespawnEvent {
                    player,
                    snapshot,
                    input_generation: self.input_generations[&player],
                    owner: false,
                };
                if self.connections.contains_key(&player) {
                    self.respawn_notices.insert((player, player), event);
                }
                for (&recipient, roster) in &self.rosters {
                    if recipient != player && roster.contains(&player) {
                        self.respawn_notices.insert((recipient, player), event);
                    }
                }
            }
        }
        for player in std::mem::take(&mut self.sync_generations) {
            if let Some(&snapshot) = self.latest.get(&player) {
                self.respawn_notices.insert(
                    (player, player),
                    PlayerRespawnEvent {
                        player,
                        snapshot,
                        input_generation: self.input_generations[&player],
                        owner: true,
                    },
                );
            }
        }
        self.flush_respawn_notices()?;
        let mut dropped_snapshots = 0;
        for (id, snapshot) in &world.players {
            if let Some(&key) = self.connections.get(id) {
                if self
                    .peers
                    .queue_latest_unreliable(key, 0, &snapshot.encode()?)
                    .is_err()
                {
                    dropped_snapshots += 1;
                }
            }
        }
        Ok(MultiplayerTick {
            world,
            dropped_snapshots,
            pending_respawn_notices: self.respawn_notices.len(),
        })
    }

    /// Queue selected remote players for one client. The caller owns interest
    /// selection and can retry with the next tick when the queue is full.
    pub fn send_remote_players(
        &mut self,
        recipient: PlayerId,
        visible: &[PlayerId],
    ) -> Result<RemoteDelivery, String> {
        let key = *self
            .connections
            .get(&recipient)
            .ok_or("Unknown recipient")?;
        if visible.len() > 1024 {
            return Err("Remote interest list exceeds limit".into());
        }
        let tick = self
            .latest
            .get(&recipient)
            .ok_or("Tick the world before sending remote players")?
            .tick;
        let mut ids = BTreeSet::new();
        for &id in visible {
            if id != recipient
                && self.latest.contains_key(&id)
                && self.connections.contains_key(&id)
            {
                ids.insert(id);
            }
        }
        let roster = self
            .rosters
            .get_mut(&recipient)
            .ok_or("Missing recipient roster")?;
        let changes: Vec<_> = roster
            .difference(&ids)
            .map(|&id| (id, false))
            .chain(ids.difference(roster).map(|&id| (id, true)))
            .collect();
        let mut result = RemoteDelivery::default();
        for (player, present) in changes {
            let event = RemoteRosterEvent {
                tick,
                player,
                present,
            }
            .encode()?;
            if self.peers.queue_reliable(key, &event).is_err() {
                result.pending_roster_events += 1;
                continue;
            }
            if present {
                roster.insert(player);
            } else {
                roster.remove(&player);
            }
        }
        let samples: Vec<_> = ids
            .intersection(roster)
            .map(|&id| RemotePlayerSample::from_snapshot(id, self.latest[&id]))
            .collect();
        // Replace the previous interest update, including batches no longer visible.
        self.peers.discard_latest_unreliable_from(key, 1)?;
        for (index, chunk) in samples.chunks(MAX_REMOTE_SAMPLES).enumerate() {
            let batch = RemotePlayerBatch {
                tick: self.latest[&chunk[0].player].tick,
                players: chunk.to_vec(),
            };
            let bytes = batch.encode()?;
            if self
                .peers
                .queue_latest_unreliable(key, 1 + index as u64, &bytes)
                .is_ok()
            {
                result.queued_batches += 1;
            } else {
                result.dropped_batches += 1;
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DatagramPeer, DatagramSocket, InputFrame, NetworkInput, PlayerSnapshot};
    use std::time::{Duration, Instant};

    #[test]
    fn reconnect_resynchronizes_input_generation() {
        let mut server = MultiplayerServer::bind(
            "127.0.0.1:0".parse().unwrap(),
            &Scene::default(),
            &[],
            SessionSettings {
                capacity: 2,
                timeout: 1.,
                reconnect_grace: 5.,
            },
            3,
        )
        .unwrap();
        let socket = DatagramSocket::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let address = socket.local_addr().unwrap();
        let SessionEvent::Joined(key) = server
            .admit_authenticated(1, address, 11, [0.; 3], 0.)
            .unwrap()
        else {
            panic!()
        };
        server.respawn_player(key.player, [20., 0., 0.]).unwrap();
        server.tick().unwrap();
        assert_eq!(
            server.poll(1.1).unwrap().events,
            [SessionEvent::Disconnected(key.player)]
        );
        assert!(matches!(
            server
                .admit_authenticated(1, address, 12, [0.; 3], 1.2)
                .unwrap(),
            SessionEvent::Reconnected(_)
        ));
        server.tick().unwrap();
        let mut peer = DatagramPeer::new(12).unwrap();
        let mut buffer = [0u8; 2048];
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut notice = None;
        while notice.is_none() {
            assert!(Instant::now() < deadline);
            server.poll(1.2).unwrap();
            while let Some((size, _)) = socket.receive(&mut buffer).unwrap() {
                for delivery in peer.receive(&buffer[..size], 1.2).unwrap() {
                    if let Delivery::Reliable(data) = delivery {
                        if data.starts_with(b"GPE1") {
                            notice = Some(PlayerRespawnEvent::decode(&data).unwrap());
                        }
                    }
                }
            }
            while let Some(packet) = peer.poll_send(1.2).unwrap() {
                socket.send(&packet, server.local_addr().unwrap()).unwrap();
            }
            std::thread::yield_now();
        }
        let notice = notice.unwrap();
        assert!(notice.owner);
        assert_eq!(notice.input_generation, 1);
        let command = GeneratedPlayerCommand {
            generation: 1,
            command: PlayerCommand {
                input: NetworkInput {
                    sequence: 1,
                    frame: InputFrame::default(),
                },
                yaw: 0.,
                pitch: 0.,
            },
        };
        peer.queue_unreliable(&command.encode().unwrap()).unwrap();
        socket
            .send(
                &peer.poll_send(1.2).unwrap().unwrap(),
                server.local_addr().unwrap(),
            )
            .unwrap();
        loop {
            assert!(Instant::now() < deadline);
            assert_eq!(server.poll(1.2).unwrap().rejected_commands, 0);
            if server.tick().unwrap().world.players[0].1.processed_input == 1 {
                break;
            }
            std::thread::yield_now();
        }
    }

    #[test]
    fn respawn_notice_retries_when_reliable_queue_is_full() {
        let mut server = MultiplayerServer::bind(
            "127.0.0.1:0".parse().unwrap(),
            &Scene::default(),
            &[],
            SessionSettings::default(),
            3,
        )
        .unwrap();
        let socket = DatagramSocket::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let key = match server
            .admit_authenticated(1, socket.local_addr().unwrap(), 10, [0.; 3], 0.)
            .unwrap()
        {
            SessionEvent::Joined(key) => key,
            _ => panic!("expected new player"),
        };
        let mut filled = 0;
        while server.peers.queue_reliable(key, b"test").is_ok() {
            filled += 1;
            assert!(filled < 4096);
        }
        assert!(filled > 0);
        server.respawn_player(key.player, [20., 0., 0.]).unwrap();
        assert_eq!(server.tick().unwrap().pending_respawn_notices, 1);
        let mut peer = DatagramPeer::new(10).unwrap();
        let mut buffer = [0u8; 2048];
        let start = Instant::now();
        let deadline = start + Duration::from_secs(5);
        let mut notice = None;
        while notice.is_none() {
            assert!(Instant::now() < deadline);
            let now = start.elapsed().as_secs_f64();
            server.poll(now).unwrap();
            while let Some((size, _)) = socket.receive(&mut buffer).unwrap() {
                for delivery in peer.receive(&buffer[..size], now).unwrap() {
                    if let Delivery::Reliable(data) = delivery {
                        if data.starts_with(b"GPE1") {
                            notice = Some(PlayerRespawnEvent::decode(&data).unwrap());
                        }
                    }
                }
            }
            while let Some(packet) = peer.poll_send(now).unwrap() {
                socket.send(&packet, server.local_addr().unwrap()).unwrap();
            }
            server.tick().unwrap();
            std::thread::yield_now();
        }
        assert_eq!(notice.unwrap().snapshot.position[0], 20.);
    }

    #[test]
    fn invalid_spawn_does_not_reserve_a_peer() {
        let mut server = MultiplayerServer::bind(
            "127.0.0.1:0".parse().unwrap(),
            &Scene::default(),
            &[],
            SessionSettings::default(),
            3,
        )
        .unwrap();
        let socket = DatagramSocket::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let address = socket.local_addr().unwrap();
        assert!(server
            .admit_authenticated(1, address, 42, [1e30, 0., 0.], 0.)
            .is_err());
        assert!(matches!(
            server
                .admit_authenticated(1, address, 42, [0.; 3], 0.)
                .unwrap(),
            SessionEvent::Joined(_)
        ));
        assert_eq!(server.tick().unwrap().dropped_snapshots, 0);
    }

    #[test]
    fn pending_remote_batches_follow_latest_interest() {
        let mut server = MultiplayerServer::bind(
            "127.0.0.1:0".parse().unwrap(),
            &Scene::default(),
            &[],
            SessionSettings::default(),
            3,
        )
        .unwrap();
        let sockets: Vec<_> = (0..3)
            .map(|_| DatagramSocket::bind("127.0.0.1:0".parse().unwrap()).unwrap())
            .collect();
        for (index, socket) in sockets.iter().enumerate() {
            server
                .admit_authenticated(
                    index as u64 + 1,
                    socket.local_addr().unwrap(),
                    10 + index as u64,
                    [index as f32 * 10., 0., 0.],
                    0.,
                )
                .unwrap();
        }
        server.tick().unwrap();
        server
            .send_remote_players(PlayerId(1), &[PlayerId(2), PlayerId(3)])
            .unwrap();
        server.tick().unwrap();
        server
            .send_remote_players(PlayerId(1), &[PlayerId(2)])
            .unwrap();
        let mut client = DatagramPeer::new(10).unwrap();
        let mut buffer = [0u8; 2048];
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut batch = None;
        while batch.is_none() && Instant::now() < deadline {
            server.poll(0.).unwrap();
            while let Some((size, _)) = sockets[0].receive(&mut buffer).unwrap() {
                for delivery in client.receive(&buffer[..size], 0.).unwrap() {
                    if let Delivery::Unreliable(data) = delivery {
                        if data.starts_with(b"GRP1") {
                            batch = Some(RemotePlayerBatch::decode(&data).unwrap());
                        }
                    }
                }
            }
            std::thread::yield_now();
        }
        let batch = batch.expect("remote batch");
        assert_eq!(batch.tick, 2);
        assert_eq!(batch.players.len(), 1);
        assert_eq!(batch.players[0].player, PlayerId(2));
    }

    #[test]
    fn runner_bounds_catchup_and_retains_fractional_time() {
        let server = MultiplayerServer::bind(
            "127.0.0.1:0".parse().unwrap(),
            &Scene::default(),
            &[],
            SessionSettings::default(),
            3,
        )
        .unwrap();
        let mut runner = MultiplayerRunner::new(server, 3).unwrap();
        assert_eq!(runner.advance(1. / 120.).unwrap().ticks.len(), 0);
        let advance = runner.advance(0.2).unwrap();
        assert_eq!(advance.ticks.len(), 3);
        assert!((advance.plan.dropped_seconds - 9. / 60.).abs() < 1e-8);
        assert!((advance.plan.alpha - 0.5).abs() < 1e-8);
        assert_eq!(advance.ticks[2].world.tick, 3);
        assert!(runner.advance(f64::NAN).is_err());
        assert_eq!(runner.advance(1. / 120.).unwrap().ticks[0].world.tick, 4);
    }

    #[test]
    fn verified_logout_releases_slot_and_removes_world_player() {
        let mut server = MultiplayerServer::bind(
            "127.0.0.1:0".parse().unwrap(),
            &Scene::default(),
            &[],
            SessionSettings {
                capacity: 1,
                ..Default::default()
            },
            3,
        )
        .unwrap();
        let socket = DatagramSocket::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let address = socket.local_addr().unwrap();
        let SessionEvent::Joined(first) = server
            .admit_authenticated(7, address, 11, [0.; 3], 0.)
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(
            server.remove_player(first.player).unwrap(),
            SessionEvent::Left(first.player)
        );
        assert!(server.remove_player(first.player).is_err());
        assert!(server.peer_stats(first.player).is_err());
        assert!(server.tick().unwrap().world.players.is_empty());
        let SessionEvent::Joined(second) = server
            .admit_authenticated(7, address, 12, [0.; 3], 0.)
            .unwrap()
        else {
            panic!()
        };
        assert_ne!(first.player, second.player);
    }

    #[test]
    fn reconnect_clears_held_input_and_accepts_fresh_sequences() {
        let mut server = MultiplayerServer::bind(
            "127.0.0.1:0".parse().unwrap(),
            &Scene::default(),
            &[],
            SessionSettings {
                capacity: 2,
                timeout: 1.,
                reconnect_grace: 5.,
            },
            600,
        )
        .unwrap();
        let address = server.local_addr().unwrap();
        let socket = DatagramSocket::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let SessionEvent::Joined(key) = server
            .admit_authenticated(7, socket.local_addr().unwrap(), 11, [0.; 3], 0.)
            .unwrap()
        else {
            panic!()
        };
        let mut transport = DatagramPeer::new(11).unwrap();
        let command = |sequence| PlayerCommand {
            input: NetworkInput {
                sequence,
                frame: InputFrame {
                    movement: [1., 0.],
                    jump_pressed: false,
                    interact_pressed: false,
                },
            },
            yaw: 0.,
            pitch: 0.,
        };
        transport
            .queue_unreliable(&command(40).encode().unwrap())
            .unwrap();
        socket
            .send(&transport.poll_send(0.).unwrap().unwrap(), address)
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut processed = 0;
        while processed == 0 && Instant::now() < deadline {
            server.poll(0.).unwrap();
            processed = server.tick().unwrap().world.players[0].1.processed_input;
            std::thread::yield_now();
        }
        assert_eq!(processed, 40);
        assert_eq!(
            server.poll(1.1).unwrap().events,
            [SessionEvent::Disconnected(key.player)]
        );
        let before = server.tick().unwrap().world.players[0].1.position[0];
        let after = server.tick().unwrap().world.players[0].1;
        assert_eq!(after.processed_input, 0);
        assert_eq!(after.position[0], before);
        let SessionEvent::Reconnected(new_key) = server
            .admit_authenticated(7, socket.local_addr().unwrap(), 12, [99.; 3], 1.2)
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(new_key.player, key.player);
        let mut fresh = DatagramPeer::new(12).unwrap();
        fresh
            .queue_unreliable(&command(1).encode().unwrap())
            .unwrap();
        socket
            .send(&fresh.poll_send(1.2).unwrap().unwrap(), address)
            .unwrap();
        let mut processed = 0;
        while processed == 0 && Instant::now() < deadline {
            server.poll(1.2).unwrap();
            processed = server.tick().unwrap().world.players[0].1.processed_input;
            std::thread::yield_now();
        }
        assert_eq!(processed, 1);
    }

    #[test]
    fn shared_server_routes_two_clients_and_returns_snapshots() {
        let mut server = MultiplayerServer::bind(
            "127.0.0.1:0".parse().unwrap(),
            &Scene::default(),
            &[],
            SessionSettings::default(),
            3,
        )
        .unwrap();
        let address = server.local_addr().unwrap();
        let sockets = [
            DatagramSocket::bind("127.0.0.1:0".parse().unwrap()).unwrap(),
            DatagramSocket::bind("127.0.0.1:0".parse().unwrap()).unwrap(),
        ];
        let mut clients = [
            DatagramPeer::new(11).unwrap(),
            DatagramPeer::new(12).unwrap(),
        ];
        for i in 0..2 {
            server
                .admit_authenticated(
                    i as u64 + 1,
                    sockets[i].local_addr().unwrap(),
                    11 + i as u64,
                    [i as f32 * 10., 0., 0.],
                    0.,
                )
                .unwrap();
            let command = PlayerCommand {
                input: NetworkInput {
                    sequence: 1,
                    frame: InputFrame {
                        movement: [if i == 0 { 1. } else { -1. }, 0.],
                        ..Default::default()
                    },
                },
                yaw: 0.,
                pitch: 0.,
            };
            clients[i]
                .queue_reliable(&command.encode().unwrap())
                .unwrap();
            while let Some(packet) = clients[i].poll_send(0.).unwrap() {
                sockets[i].send(&packet, address).unwrap();
            }
        }
        let start = Instant::now();
        let deadline = start + Duration::from_secs(5);
        let mut buffer = [0u8; 2048];
        while clients.iter().any(|c| c.pending_reliable() != 0) && Instant::now() < deadline {
            let now = start.elapsed().as_secs_f64();
            server.poll(now).unwrap();
            for i in 0..2 {
                while let Some((n, _)) = sockets[i].receive(&mut buffer).unwrap() {
                    clients[i].receive(&buffer[..n], now).unwrap();
                }
                while let Some(packet) = clients[i].poll_send(now).unwrap() {
                    sockets[i].send(&packet, address).unwrap();
                }
            }
            std::thread::yield_now();
        }
        assert!(clients.iter().all(|c| c.pending_reliable() == 0));
        let tick = server.tick().unwrap();
        assert_eq!(tick.dropped_snapshots, 0);
        let mut snapshots = [None; 2];
        while snapshots.iter().any(Option::is_none) && Instant::now() < deadline {
            let now = start.elapsed().as_secs_f64();
            server.poll(now).unwrap();
            for i in 0..2 {
                while let Some((n, _)) = sockets[i].receive(&mut buffer).unwrap() {
                    for delivery in clients[i].receive(&buffer[..n], now).unwrap() {
                        let Delivery::Unreliable(data) = delivery else {
                            panic!()
                        };
                        snapshots[i] = Some(PlayerSnapshot::decode(&data).unwrap());
                    }
                }
            }
            std::thread::yield_now();
        }
        let [Some(a), Some(b)] = snapshots else {
            panic!("Missing snapshots")
        };
        assert_eq!((a.processed_input, b.processed_input), (1, 1));
        assert!(a.position[0] > 0. && b.position[0] < 10.);
        let delivery = server
            .send_remote_players(PlayerId(1), &[PlayerId(2), PlayerId(2), PlayerId(1)])
            .unwrap();
        assert_eq!(delivery.queued_batches, 1);
        assert_eq!(delivery.dropped_batches, 0);
        let mut remote = None;
        let mut roster = None;
        while (remote.is_none() || roster.is_none()) && Instant::now() < deadline {
            let now = start.elapsed().as_secs_f64();
            server.poll(now).unwrap();
            while let Some((n, _)) = sockets[0].receive(&mut buffer).unwrap() {
                for delivery in clients[0].receive(&buffer[..n], now).unwrap() {
                    match delivery {
                        Delivery::Unreliable(data) => {
                            remote = Some(RemotePlayerBatch::decode(&data).unwrap())
                        }
                        Delivery::Reliable(data) => {
                            roster = Some(RemoteRosterEvent::decode(&data).unwrap())
                        }
                    }
                }
            }
            std::thread::yield_now();
        }
        let remote = remote.expect("remote batch");
        let roster = roster.expect("roster event");
        assert_eq!(roster.player, PlayerId(2));
        assert!(roster.present);
        assert_eq!(remote.tick, tick.world.tick);
        assert_eq!(remote.players.len(), 1);
        assert_eq!(remote.players[0].player, PlayerId(2));
        assert_eq!(remote.players[0].position, b.position);
    }
}
