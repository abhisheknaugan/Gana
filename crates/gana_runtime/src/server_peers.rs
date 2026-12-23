use crate::{
    ConnectionKey, DatagramPeer, DatagramSocket, Delivery, PlayerId, SessionEvent, SessionHost,
    SessionSettings, SnapshotSender,
};
use std::{collections::BTreeMap, net::SocketAddr};

const MAX_RECEIVES: usize = 256;
const MAX_SENDS_PER_PEER: usize = 64;

struct Peer {
    key: ConnectionKey,
    address: SocketAddr,
    session: u64,
    transport: DatagramPeer,
}

#[derive(Default)]
pub struct ServerPoll {
    pub events: Vec<SessionEvent>,
    pub messages: Vec<(ConnectionKey, Delivery)>,
    pub rejected_packets: usize,
}

/// Routes UDP packets for externally authenticated clients. The caller must
/// authenticate identities and issue fresh unpredictable session IDs before admission.
pub struct ServerPeers {
    socket: DatagramSocket,
    host: SessionHost,
    peers: BTreeMap<PlayerId, Peer>,
}

impl ServerPeers {
    pub fn bind(address: SocketAddr, settings: SessionSettings) -> Result<Self, String> {
        let host = SessionHost::new(settings)?;
        let socket = DatagramSocket::bind(address).map_err(|e| e.to_string())?;
        Ok(Self {
            socket,
            host,
            peers: BTreeMap::new(),
        })
    }

    pub fn local_addr(&self) -> Result<SocketAddr, String> {
        self.socket.local_addr().map_err(|e| e.to_string())
    }

    /// Call only after authenticating the identity and verifying its address.
    pub fn admit_authenticated(
        &mut self,
        identity: u64,
        address: SocketAddr,
        session: u64,
        now: f64,
    ) -> Result<SessionEvent, String> {
        if self
            .peers
            .values()
            .any(|p| p.address == address || p.session == session)
        {
            return Err("Address or session already connected".into());
        }
        let transport = DatagramPeer::new(session)?;
        let event = self.host.join(identity, now)?;
        let key = match event {
            SessionEvent::Joined(key) | SessionEvent::Reconnected(key) => key,
            _ => unreachable!(),
        };
        self.peers.insert(
            key.player,
            Peer {
                key,
                address,
                session,
                transport,
            },
        );
        Ok(event)
    }

    pub fn queue_reliable(&mut self, key: ConnectionKey, data: &[u8]) -> Result<(), String> {
        self.peer_mut(key)?.transport.queue_reliable(data)
    }

    pub fn queue_unreliable(&mut self, key: ConnectionKey, data: &[u8]) -> Result<(), String> {
        self.peer_mut(key)?.transport.queue_unreliable(data)
    }
    pub fn queue_latest_unreliable(
        &mut self,
        key: ConnectionKey,
        stream: u64,
        data: &[u8],
    ) -> Result<(), String> {
        self.peer_mut(key)?
            .transport
            .queue_latest_unreliable(stream, data)
    }
    pub fn discard_latest_unreliable_from(
        &mut self,
        key: ConnectionKey,
        first_stream: u64,
    ) -> Result<(), String> {
        self.peer_mut(key)?
            .transport
            .discard_latest_unreliable_from(first_stream);
        Ok(())
    }

    /// Inspect transport counters for the current connection generation.
    pub fn peer_stats(&self, key: ConnectionKey) -> Result<crate::NetworkStats, String> {
        self.peers
            .get(&key.player)
            .filter(|peer| peer.key == key)
            .map(|peer| peer.transport.stats())
            .ok_or_else(|| "Stale connection".into())
    }

    /// Permanently remove a connected peer without a reconnect grace period.
    pub fn leave(&mut self, key: ConnectionKey) -> Result<SessionEvent, String> {
        self.peer_mut(key)?;
        let event = self.host.leave(key)?;
        self.peers.remove(&key.player);
        Ok(event)
    }

    /// Queue the next bounded portion of this client's snapshot.
    pub fn pump_snapshot(
        &mut self,
        key: ConnectionKey,
        snapshot: &mut SnapshotSender,
    ) -> Result<usize, String> {
        snapshot.pump(&mut self.peer_mut(key)?.transport)
    }

    fn peer_mut(&mut self, key: ConnectionKey) -> Result<&mut Peer, String> {
        self.peers
            .get_mut(&key.player)
            .filter(|p| p.key == key)
            .ok_or_else(|| "Stale connection".into())
    }

    /// Poll expiry, receive bounded traffic and flush outgoing packets.
    pub fn poll(&mut self, now: f64) -> Result<ServerPoll, String> {
        let mut result = ServerPoll {
            events: self.host.tick(now)?,
            ..Default::default()
        };
        for event in &result.events {
            match event {
                SessionEvent::Disconnected(id) | SessionEvent::Left(id) => {
                    self.peers.remove(id);
                }
                _ => {}
            }
        }
        let mut buffer = [0u8; 65535];
        for _ in 0..MAX_RECEIVES {
            let Some((size, address)) = self
                .socket
                .receive(&mut buffer)
                .map_err(|e| e.to_string())?
            else {
                break;
            };
            let Some(peer) = self.peers.values_mut().find(|p| p.address == address) else {
                result.rejected_packets += 1;
                continue;
            };
            let Ok(deliveries) = peer.transport.receive(&buffer[..size], now) else {
                result.rejected_packets += 1;
                continue;
            };
            // Replayed datagrams must not extend a connection's lifetime.
            if peer.transport.last_packet_fresh() {
                self.host.heartbeat(peer.key, now)?;
            }
            result
                .messages
                .extend(deliveries.into_iter().map(|d| (peer.key, d)));
        }
        let mut failed = Vec::new();
        for peer in self.peers.values_mut() {
            for _ in 0..MAX_SENDS_PER_PEER {
                match peer.transport.poll_send(now) {
                    Ok(Some(packet)) => {
                        self.socket
                            .send(&packet, peer.address)
                            .map_err(|e| e.to_string())?;
                    }
                    Ok(None) => break,
                    Err(_) => {
                        failed.push(peer.key);
                        break;
                    }
                }
            }
        }
        for key in failed {
            self.peers.remove(&key.player);
            result.events.push(self.host.disconnect(key, now)?);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ReplicationWorld, SnapshotReceiver};
    use std::time::{Duration, Instant};

    #[test]
    fn duplicate_packets_do_not_refresh_session_timeout() {
        let mut server = ServerPeers::bind(
            "127.0.0.1:0".parse().unwrap(),
            SessionSettings {
                capacity: 1,
                timeout: 1.,
                reconnect_grace: 2.,
            },
        )
        .unwrap();
        let socket = DatagramSocket::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let SessionEvent::Joined(key) = server
            .admit_authenticated(1, socket.local_addr().unwrap(), 42, 0.)
            .unwrap()
        else {
            panic!()
        };
        let mut peer = DatagramPeer::new(42).unwrap();
        let packet = peer.keepalive(0.).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        for (count, now) in [(1, 0.), (2, 0.8)] {
            socket.send(&packet, server.local_addr().unwrap()).unwrap();
            while server.peer_stats(key).unwrap().packets_received < count {
                assert!(Instant::now() < deadline);
                server.poll(now).unwrap();
                std::thread::yield_now();
            }
        }
        assert_eq!(server.peer_stats(key).unwrap().duplicate_packets, 1);
        assert_eq!(
            server.poll(1.1).unwrap().events,
            [SessionEvent::Disconnected(key.player)]
        );
    }

    #[test]
    fn snapshot_round_trips_through_server_udp_router() {
        let mut server =
            ServerPeers::bind("127.0.0.1:0".parse().unwrap(), SessionSettings::default()).unwrap();
        let socket = DatagramSocket::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let address = server.local_addr().unwrap();
        let SessionEvent::Joined(key) = server
            .admit_authenticated(1, socket.local_addr().unwrap(), 42, 0.)
            .unwrap()
        else {
            panic!()
        };
        let mut world = ReplicationWorld::default();
        let entity = world.spawn().unwrap();
        for component in 0..32 {
            world
                .set(entity, component, &vec![component as u8; 4096])
                .unwrap();
        }
        let mut sender = SnapshotSender::default();
        let mut receiver = SnapshotReceiver::default();
        let mut client = DatagramPeer::new(42).unwrap();
        sender.begin(&world, 1).unwrap();
        let start = Instant::now();
        let deadline = start + Duration::from_secs(5);
        let mut buffer = [0u8; 2048];
        let mut acknowledged = false;
        while Instant::now() < deadline && !acknowledged {
            let now = start.elapsed().as_secs_f64();
            server.pump_snapshot(key, &mut sender).unwrap();
            for (sender_key, delivery) in server.poll(now).unwrap().messages {
                assert_eq!(sender_key, key);
                let Delivery::Reliable(ack) = delivery else {
                    panic!()
                };
                sender.acknowledge(&ack).unwrap();
                acknowledged = true;
            }
            while let Some((n, _)) = socket.receive(&mut buffer).unwrap() {
                for delivery in client.receive(&buffer[..n], now).unwrap() {
                    let Delivery::Reliable(fragment) = delivery else {
                        panic!()
                    };
                    if let Some(ack) = receiver.receive(&fragment, now).unwrap() {
                        client.queue_reliable(&ack).unwrap();
                    }
                }
            }
            while let Some(packet) = client.poll_send(now).unwrap() {
                socket.send(&packet, address).unwrap();
            }
            std::thread::yield_now();
        }
        assert!(acknowledged);
        assert_eq!(receiver.replica().get(entity, 31).unwrap(), vec![31; 4096]);
    }

    #[test]
    fn routes_authenticated_peers_and_rejects_stale_connections() {
        let mut server = ServerPeers::bind(
            "127.0.0.1:0".parse().unwrap(),
            SessionSettings {
                capacity: 2,
                timeout: 2.,
                reconnect_grace: 3.,
            },
        )
        .unwrap();
        let client = DatagramSocket::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let stranger = DatagramSocket::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let SessionEvent::Joined(key) = server
            .admit_authenticated(7, client.local_addr().unwrap(), 91, 0.)
            .unwrap()
        else {
            panic!()
        };
        assert!(server
            .admit_authenticated(8, client.local_addr().unwrap(), 92, 0.)
            .is_err());
        stranger
            .send(b"unknown", server.local_addr().unwrap())
            .unwrap();
        let mut transport = DatagramPeer::new(91).unwrap();
        transport.queue_reliable(b"hello").unwrap();
        client
            .send(
                &transport.poll_send(0.).unwrap().unwrap(),
                server.local_addr().unwrap(),
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut rejected = 0;
        let mut received = false;
        while Instant::now() < deadline && (!received || rejected == 0) {
            let poll = server.poll(0.1).unwrap();
            rejected += poll.rejected_packets;
            for (sender, delivery) in poll.messages {
                assert_eq!(sender, key);
                assert_eq!(delivery, Delivery::Reliable(b"hello".to_vec()));
                received = true;
            }
            std::thread::yield_now();
        }
        assert!(received && rejected > 0);
        server.queue_reliable(key, b"reply").unwrap();
        assert_eq!(server.peer_stats(key).unwrap().pending_reliable, 1);
        server.poll(0.2).unwrap();
        let stats = server.peer_stats(key).unwrap();
        assert!(stats.packets_received > 0 && stats.packets_sent > 0);
        let mut buffer = [0u8; 2048];
        let mut reply = false;
        while Instant::now() < deadline && !reply {
            if let Some((n, _)) = client.receive(&mut buffer).unwrap() {
                reply = transport
                    .receive(&buffer[..n], 0.2)
                    .unwrap()
                    .contains(&Delivery::Reliable(b"reply".to_vec()));
            }
            std::thread::yield_now();
        }
        assert!(reply);
        assert_eq!(
            server.poll(2.1).unwrap().events,
            [SessionEvent::Disconnected(key.player)]
        );
        assert!(server.queue_reliable(key, b"stale").is_err());
        assert!(server.peer_stats(key).is_err());
        let SessionEvent::Reconnected(new_key) = server
            .admit_authenticated(7, client.local_addr().unwrap(), 92, 2.2)
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(key.player, new_key.player);
        assert_ne!(key.generation, new_key.generation);
        assert_eq!(server.peer_stats(new_key).unwrap().packets_received, 0);
        assert!(server.peer_stats(key).is_err());
        assert!(server.queue_reliable(key, b"stale").is_err());
    }
}
