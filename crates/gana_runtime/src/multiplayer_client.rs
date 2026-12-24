use crate::{
    Character, DatagramPeer, DatagramSocket, Delivery, GeneratedPlayerCommand, InputFrame,
    NetworkInput, NetworkStats, PlayerCommand, PlayerPrediction, PlayerRespawnEvent,
    PlayerSnapshot, RemotePlayerBatch, RemotePlayerSample, RemoteRoster, RemoteRosterEvent,
};
use std::net::SocketAddr;

#[derive(Default)]
pub struct ClientPoll {
    /// Most recent newly received local authoritative snapshot.
    pub snapshot: Option<PlayerSnapshot>,
    pub remote_updates: usize,
    /// Authoritative discontinuities. The caller can snap local prediction for
    /// its own player using the event snapshot.
    pub respawns: Vec<PlayerRespawnEvent>,
    pub rejected_packets: usize,
}

/// Client endpoint for a session established and authenticated by the caller.
/// Session IDs and source-address checks do not provide cryptographic security.
pub struct MultiplayerClient {
    socket: DatagramSocket,
    server: SocketAddr,
    transport: DatagramPeer,
    roster: RemoteRoster,
    last_snapshot_tick: u64,
    keepalive_interval: f64,
    last_send: Option<f64>,
    input_generation: u64,
}

impl MultiplayerClient {
    pub fn bind(
        address: SocketAddr,
        server: SocketAddr,
        session: u64,
        track_capacity: usize,
        extrapolation: f64,
    ) -> Result<Self, String> {
        Ok(Self {
            socket: DatagramSocket::bind(address).map_err(|e| e.to_string())?,
            server,
            transport: DatagramPeer::new(session)?,
            roster: RemoteRoster::new(track_capacity, extrapolation)?,
            last_snapshot_tick: 0,
            keepalive_interval: 1.,
            last_send: None,
            input_generation: 0,
        })
    }

    pub fn local_addr(&self) -> Result<SocketAddr, String> {
        self.socket.local_addr().map_err(|e| e.to_string())
    }

    pub fn roster(&self) -> &RemoteRoster {
        &self.roster
    }

    pub fn stats(&self) -> NetworkStats {
        self.transport.stats()
    }

    /// Set an idle heartbeat interval shorter than the server's session timeout.
    pub fn set_keepalive_interval(&mut self, seconds: f64) -> Result<(), String> {
        if !seconds.is_finite() || seconds <= 0. {
            return Err("Invalid keepalive interval".into());
        }
        self.keepalive_interval = seconds;
        Ok(())
    }

    /// Queue a best-effort command. Sequence numbers are assigned by the caller.
    pub fn send_command(&mut self, command: PlayerCommand) -> Result<(), String> {
        let bytes = if self.input_generation == 0 {
            command.encode()?
        } else {
            GeneratedPlayerCommand {
                generation: self.input_generation,
                command,
            }
            .encode()?
        };
        self.transport.queue_unreliable(&bytes)
    }

    /// Predict a quantized input and queue its matching command atomically.
    /// The step must use the same movement rules as the server.
    pub fn send_predicted(
        &mut self,
        prediction: &mut PlayerPrediction,
        frame: InputFrame,
        yaw: f32,
        pitch: f32,
        step: impl FnOnce(&Character, &InputFrame) -> Result<Character, String>,
    ) -> Result<NetworkInput, String> {
        PlayerCommand {
            input: NetworkInput { sequence: 1, frame },
            yaw,
            pitch,
        }
        .encode()?;
        if !self.transport.unreliable_available() {
            return Err("Unreliable send queue unavailable".into());
        }
        let input = prediction.predict(frame, step)?;
        self.send_command(PlayerCommand { input, yaw, pitch })?;
        Ok(input)
    }

    /// Receive bounded traffic, apply roster events and flush outgoing packets.
    pub fn poll(&mut self, now: f64) -> Result<ClientPoll, String> {
        let mut result = ClientPoll::default();
        let mut buffer = [0u8; 65535];
        for _ in 0..256 {
            let Some((size, address)) = self
                .socket
                .receive(&mut buffer)
                .map_err(|e| e.to_string())?
            else {
                break;
            };
            if address != self.server {
                result.rejected_packets += 1;
                continue;
            }
            let Ok(deliveries) = self.transport.receive(&buffer[..size], now) else {
                result.rejected_packets += 1;
                continue;
            };
            for delivery in deliveries {
                let accepted = match delivery {
                    Delivery::Reliable(data) if data.starts_with(b"GPE1") => {
                        PlayerRespawnEvent::decode(&data).and_then(|event| {
                            if event.owner {
                                if event.input_generation < self.input_generation {
                                    return Ok(0);
                                }
                                self.input_generation = event.input_generation;
                            }
                            let updated = self.roster.snap(
                                event.snapshot.tick,
                                RemotePlayerSample::from_snapshot(event.player, event.snapshot),
                            )?;
                            result.respawns.push(event);
                            Ok(usize::from(updated))
                        })
                    }
                    Delivery::Reliable(data) => RemoteRosterEvent::decode(&data)
                        .and_then(|event| self.roster.apply_event(event))
                        .map(|()| 0),
                    Delivery::Unreliable(data) if data.starts_with(b"GPS1") => {
                        PlayerSnapshot::decode(&data).map(|snapshot| {
                            if snapshot.tick > self.last_snapshot_tick {
                                self.last_snapshot_tick = snapshot.tick;
                                result.snapshot = Some(snapshot);
                            }
                            0
                        })
                    }
                    Delivery::Unreliable(data) => RemotePlayerBatch::decode(&data)
                        .and_then(|batch| self.roster.apply_batch(&batch)),
                };
                match accepted {
                    Ok(updates) => result.remote_updates += updates,
                    Err(_) => result.rejected_packets += 1,
                }
            }
        }
        for _ in 0..64 {
            let Some(packet) = self.transport.poll_send(now)? else {
                break;
            };
            self.socket
                .send(&packet, self.server)
                .map_err(|e| e.to_string())?;
            self.last_send = Some(now);
        }
        if self
            .last_send
            .is_none_or(|last| now - last >= self.keepalive_interval)
        {
            let packet = self.transport.keepalive(now)?;
            self.socket
                .send(&packet, self.server)
                .map_err(|e| e.to_string())?;
            self.last_send = Some(now);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{InputFrame, MultiplayerServer, NetworkInput, PlayerId, SessionSettings};
    use gana_core::Scene;
    use std::time::{Duration, Instant};

    #[test]
    fn respawn_fences_queued_old_commands_and_accepts_new_generation() {
        let mut server = MultiplayerServer::bind(
            "127.0.0.1:0".parse().unwrap(),
            &Scene::default(),
            &[],
            SessionSettings::default(),
            3,
        )
        .unwrap();
        let mut client = MultiplayerClient::bind(
            "127.0.0.1:0".parse().unwrap(),
            server.local_addr().unwrap(),
            51,
            4,
            0.1,
        )
        .unwrap();
        let player = match server
            .admit_authenticated(1, client.local_addr().unwrap(), 51, [0.; 3], 0.)
            .unwrap()
        {
            crate::SessionEvent::Joined(key) => key.player,
            _ => panic!("expected new player"),
        };
        let command = |sequence| PlayerCommand {
            input: NetworkInput {
                sequence,
                frame: InputFrame::default(),
            },
            yaw: 0.,
            pitch: 0.,
        };
        client.send_command(command(1)).unwrap();
        server.respawn_player(player, [20., 0., 0.]).unwrap();
        server.tick().unwrap();
        let start = Instant::now();
        let deadline = start + Duration::from_secs(5);
        let mut rejected = 0;
        let mut notified = false;
        while rejected == 0 || !notified {
            assert!(Instant::now() < deadline);
            let now = start.elapsed().as_secs_f64();
            let poll = client.poll(now).unwrap();
            notified |= poll
                .respawns
                .iter()
                .any(|event| event.owner && event.input_generation == 1);
            rejected += server.poll(now).unwrap().rejected_commands;
            std::thread::yield_now();
        }
        client.send_command(command(2)).unwrap();
        loop {
            assert!(Instant::now() < deadline);
            let now = start.elapsed().as_secs_f64();
            client.poll(now).unwrap();
            assert_eq!(server.poll(now).unwrap().rejected_commands, 0);
            let tick = server.tick().unwrap();
            if tick
                .world
                .players
                .iter()
                .any(|(id, snapshot)| *id == player && snapshot.processed_input == 2)
            {
                break;
            }
            std::thread::yield_now();
        }
    }

    #[test]
    fn respawn_notice_reaches_owner_and_interested_remote_client() {
        let mut server = MultiplayerServer::bind(
            "127.0.0.1:0".parse().unwrap(),
            &Scene::default(),
            &[],
            SessionSettings::default(),
            3,
        )
        .unwrap();
        let mut owner = MultiplayerClient::bind(
            "127.0.0.1:0".parse().unwrap(),
            server.local_addr().unwrap(),
            41,
            4,
            0.1,
        )
        .unwrap();
        let mut observer = MultiplayerClient::bind(
            "127.0.0.1:0".parse().unwrap(),
            server.local_addr().unwrap(),
            42,
            4,
            0.1,
        )
        .unwrap();
        let joined = |event| match event {
            crate::SessionEvent::Joined(key) => key.player,
            _ => panic!("expected new player"),
        };
        let player = joined(
            server
                .admit_authenticated(1, owner.local_addr().unwrap(), 41, [0.; 3], 0.)
                .unwrap(),
        );
        let viewer = joined(
            server
                .admit_authenticated(2, observer.local_addr().unwrap(), 42, [1., 0., 0.], 0.)
                .unwrap(),
        );
        server.tick().unwrap();
        server.send_remote_players(viewer, &[player]).unwrap();
        let start = Instant::now();
        let deadline = start + Duration::from_secs(5);
        while observer
            .roster()
            .tracks()
            .sample(player, 1.)
            .unwrap()
            .is_none()
        {
            assert!(Instant::now() < deadline);
            let now = start.elapsed().as_secs_f64();
            server.poll(now).unwrap();
            owner.poll(now).unwrap();
            observer.poll(now).unwrap();
            std::thread::yield_now();
        }
        server.respawn_player(player, [50., 0., 0.]).unwrap();
        server.tick().unwrap();
        let mut owner_event = None;
        let mut remote_event = None;
        while owner_event.is_none() || remote_event.is_none() {
            assert!(Instant::now() < deadline);
            let now = start.elapsed().as_secs_f64();
            server.poll(now).unwrap();
            owner_event =
                owner_event.or_else(|| owner.poll(now).unwrap().respawns.into_iter().next());
            remote_event =
                remote_event.or_else(|| observer.poll(now).unwrap().respawns.into_iter().next());
            std::thread::yield_now();
        }
        let owner_event = owner_event.unwrap();
        assert_eq!(owner_event.player, player);
        assert!(owner_event.owner);
        let mut prediction = PlayerPrediction::new(Character::new([0.; 3]).unwrap(), 4).unwrap();
        prediction.snap(owner_event.snapshot).unwrap();
        assert_eq!(prediction.character().position[0], 50.);
        let remote_event = remote_event.unwrap();
        assert!(!remote_event.owner);
        assert_eq!(remote_event.snapshot.position[0], 50.);
        assert_eq!(
            observer
                .roster()
                .tracks()
                .sample(player, 1.)
                .unwrap()
                .unwrap()
                .position[0],
            50.
        );
    }

    #[test]
    fn predicted_input_reconciles_against_loopback_authority() {
        let scene = Scene::default();
        let mut server = MultiplayerServer::bind(
            "127.0.0.1:0".parse().unwrap(),
            &scene,
            &[],
            SessionSettings::default(),
            3,
        )
        .unwrap();
        let mut client = MultiplayerClient::bind(
            "127.0.0.1:0".parse().unwrap(),
            server.local_addr().unwrap(),
            42,
            8,
            0.1,
        )
        .unwrap();
        server
            .admit_authenticated(1, client.local_addr().unwrap(), 42, [0.; 3], 0.)
            .unwrap();
        let mut prediction = PlayerPrediction::new(Character::new([0.; 3]).unwrap(), 16).unwrap();
        let step = |character: &Character, input: &InputFrame| {
            let mut next = character.clone();
            next.step(&scene, *input, 1. / 60.)?;
            Ok(next)
        };
        let start = Instant::now();
        let deadline = start + Duration::from_secs(5);
        let mut acknowledged = 0;
        for sequence in 1..=3 {
            client
                .send_predicted(
                    &mut prediction,
                    InputFrame {
                        movement: [1., 0.],
                        ..Default::default()
                    },
                    0.,
                    0.,
                    step,
                )
                .unwrap();
            while acknowledged < sequence && Instant::now() < deadline {
                let now = start.elapsed().as_secs_f64();
                client.poll(now).unwrap();
                server.poll(now).unwrap();
                server.tick().unwrap();
                server.poll(now).unwrap();
                if let Some(snapshot) = client.poll(now).unwrap().snapshot {
                    prediction.reconcile(snapshot, step).unwrap();
                    acknowledged = snapshot.processed_input;
                }
                std::thread::yield_now();
            }
            assert_eq!(acknowledged, sequence);
            assert_eq!(prediction.pending(), 0);
        }
    }

    #[test]
    fn idle_keepalives_preserve_a_connected_session() {
        let mut server = MultiplayerServer::bind(
            "127.0.0.1:0".parse().unwrap(),
            &Scene::default(),
            &[],
            SessionSettings {
                capacity: 1,
                timeout: 0.5,
                reconnect_grace: 1.,
            },
            3,
        )
        .unwrap();
        let mut client = MultiplayerClient::bind(
            "127.0.0.1:0".parse().unwrap(),
            server.local_addr().unwrap(),
            42,
            8,
            0.1,
        )
        .unwrap();
        server
            .admit_authenticated(1, client.local_addr().unwrap(), 42, [0.; 3], 0.)
            .unwrap();
        assert!(client.set_keepalive_interval(f64::NAN).is_err());
        client.set_keepalive_interval(0.19).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        for i in 0..8 {
            let now = f64::from(i) * 0.2;
            client.poll(now).unwrap();
            while server.peer_stats(PlayerId(1)).unwrap().packets_received < i as u64 + 1 {
                assert!(Instant::now() < deadline);
                assert!(server.poll(now).unwrap().events.is_empty());
                std::thread::yield_now();
            }
        }
        assert!(server.peer_stats(PlayerId(1)).is_ok());
    }

    #[test]
    fn predicted_commands_preserve_history_when_queue_or_view_is_invalid() {
        let mut client = MultiplayerClient::bind(
            "127.0.0.1:0".parse().unwrap(),
            "127.0.0.1:9".parse().unwrap(),
            42,
            8,
            0.1,
        )
        .unwrap();
        let mut prediction = PlayerPrediction::new(Character::new([0.; 3]).unwrap(), 8).unwrap();
        let step = |character: &Character, _: &InputFrame| Ok(character.clone());
        assert!(client
            .send_predicted(&mut prediction, InputFrame::default(), f32::NAN, 0., step)
            .is_err());
        assert_eq!(prediction.pending(), 0);
        assert!(client
            .send_predicted(&mut prediction, InputFrame::default(), 0., 0., |_, _| Err(
                "step failed".into()
            ))
            .is_err());
        assert_eq!(prediction.pending(), 0);
        let input = client
            .send_predicted(&mut prediction, InputFrame::default(), 0., 0., step)
            .unwrap();
        assert_eq!(input.sequence, 1);
        let command = PlayerCommand {
            input,
            yaw: 0.,
            pitch: 0.,
        };
        for _ in 0..255 {
            client.send_command(command).unwrap();
        }
        assert!(client
            .send_predicted(&mut prediction, InputFrame::default(), 0., 0., step)
            .is_err());
        assert_eq!(prediction.pending(), 1);
    }

    #[test]
    fn client_routes_commands_snapshots_and_remote_rosters() {
        let mut server = MultiplayerServer::bind(
            "127.0.0.1:0".parse().unwrap(),
            &Scene::default(),
            &[],
            SessionSettings::default(),
            3,
        )
        .unwrap();
        let address = server.local_addr().unwrap();
        let mut client =
            MultiplayerClient::bind("127.0.0.1:0".parse().unwrap(), address, 42, 8, 0.1).unwrap();
        let other = DatagramSocket::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        server
            .admit_authenticated(1, client.local_addr().unwrap(), 42, [0.; 3], 0.)
            .unwrap();
        server
            .admit_authenticated(2, other.local_addr().unwrap(), 43, [10., 0., 0.], 0.)
            .unwrap();
        other
            .send(b"unknown", client.local_addr().unwrap())
            .unwrap();
        client
            .send_command(PlayerCommand {
                input: NetworkInput {
                    sequence: 1,
                    frame: InputFrame {
                        movement: [1., 0.],
                        ..Default::default()
                    },
                },
                yaw: 0.,
                pitch: 0.,
            })
            .unwrap();
        let start = Instant::now();
        let deadline = start + Duration::from_secs(5);
        let mut rejected = client.poll(0.).unwrap().rejected_packets;
        let mut snapshot = None;
        let mut updates = 0;
        while Instant::now() < deadline
            && (snapshot.is_none_or(|s: PlayerSnapshot| s.processed_input != 1)
                || updates == 0
                || rejected == 0)
        {
            let now = start.elapsed().as_secs_f64();
            assert_eq!(server.poll(now).unwrap().rejected_commands, 0);
            server.tick().unwrap();
            server
                .send_remote_players(PlayerId(1), &[PlayerId(2)])
                .unwrap();
            server.poll(now).unwrap();
            let poll = client.poll(now).unwrap();
            rejected += poll.rejected_packets;
            updates += poll.remote_updates;
            if poll.snapshot.is_some() {
                snapshot = poll.snapshot;
            }
            std::thread::yield_now();
        }
        assert!(rejected > 0 && updates > 0);
        assert_eq!(snapshot.unwrap().processed_input, 1);
        assert!(client.roster().tracks().grounded(PlayerId(2)).is_some());
    }
}
