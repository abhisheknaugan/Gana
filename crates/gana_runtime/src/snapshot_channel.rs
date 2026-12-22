use crate::{
    DatagramPeer, FragmentAssembler, Fragmenter, ReplicaStore, ReplicationDelta, ReplicationSender,
    ReplicationWorld,
};
use std::collections::VecDeque;

const QUEUE_WINDOW: usize = 64;
const ACK_MAGIC: &[u8; 4] = b"GRA1";

/// One client's authoritative snapshot stream. The caller owns authentication
/// and routes reliable payloads to the corresponding peer.
#[derive(Default)]
pub struct SnapshotSender {
    baselines: ReplicationSender,
    fragments: VecDeque<Vec<u8>>,
    awaiting: Option<u64>,
}
impl SnapshotSender {
    pub fn begin(&mut self, world: &ReplicationWorld, tick: u64) -> Result<(), String> {
        if tick == 0 || self.awaiting.is_some() {
            return Err("Snapshot already in flight or invalid tick".into());
        }
        let bytes = self.baselines.snapshot(world, tick)?.encode()?;
        self.fragments = Fragmenter::new(tick, &bytes)?.collect();
        self.awaiting = Some(tick);
        Ok(())
    }

    /// Fill a bounded portion of the peer's reliable queue. Call again as
    /// acknowledgements free space. Other reliable messages may share the peer.
    pub fn pump(&mut self, peer: &mut DatagramPeer) -> Result<usize, String> {
        let mut queued = 0;
        while peer.pending_reliable() < QUEUE_WINDOW && peer.reliable_available()? {
            let Some(fragment) = self.fragments.front() else {
                break;
            };
            peer.queue_reliable(fragment)?;
            self.fragments.pop_front();
            queued += 1;
        }
        Ok(queued)
    }

    /// Accept only the application acknowledgement for the current snapshot.
    pub fn acknowledge(&mut self, bytes: &[u8]) -> Result<(), String> {
        if bytes.len() != 12 || &bytes[..4] != ACK_MAGIC {
            return Err("Invalid snapshot acknowledgement".into());
        }
        let tick = u64::from_le_bytes(bytes[4..].try_into().unwrap());
        if self.awaiting != Some(tick) || !self.fragments.is_empty() {
            return Err("Unexpected snapshot acknowledgement".into());
        }
        self.baselines.acknowledge(tick)?;
        self.awaiting = None;
        Ok(())
    }
}

/// Reassembles and applies snapshots before producing an application ack.
#[derive(Default)]
pub struct SnapshotReceiver {
    fragments: FragmentAssembler,
    replica: ReplicaStore,
}
impl SnapshotReceiver {
    pub fn receive(&mut self, fragment: &[u8], now: f64) -> Result<Option<Vec<u8>>, String> {
        let Some(bytes) = self.fragments.push(fragment, now)? else {
            return Ok(None);
        };
        let delta = ReplicationDelta::decode(&bytes)?;
        self.replica.apply(&delta)?;
        let mut ack = ACK_MAGIC.to_vec();
        ack.extend(delta.tick.to_le_bytes());
        Ok(Some(ack))
    }

    pub fn replica(&self) -> &ReplicaStore {
        &self.replica
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Delivery;

    #[test]
    fn large_snapshot_streams_with_loss_and_uses_acknowledged_baseline() {
        let mut world = ReplicationWorld::default();
        let a = world.spawn().unwrap();
        let b = world.spawn().unwrap();
        for entity in [a, b] {
            for component in 0..64 {
                world
                    .set(entity, component, &vec![component as u8; 4096])
                    .unwrap();
            }
        }
        let mut sender = SnapshotSender::default();
        let mut receiver = SnapshotReceiver::default();
        let mut server = DatagramPeer::new(42).unwrap();
        let mut client = DatagramPeer::new(42).unwrap();
        let mut now = 0.;
        let mut packets = 0;
        for tick in [1, 2] {
            if tick == 2 {
                world.set(a, 0, b"changed").unwrap();
            }
            sender.begin(&world, tick).unwrap();
            assert!(sender.begin(&world, tick + 1).is_err());
            assert!(sender.acknowledge(b"invalid").is_err());
            for _ in 0..2000 {
                sender.pump(&mut server).unwrap();
                let mut outbound = Vec::new();
                while let Some(packet) = server.poll_send(now).unwrap() {
                    packets += 1;
                    if packets % 11 != 0 {
                        outbound.push(packet);
                    }
                }
                for group in outbound.chunks(8) {
                    for packet in group.iter().rev() {
                        for delivery in client.receive(packet, now).unwrap() {
                            let Delivery::Reliable(fragment) = delivery else {
                                panic!()
                            };
                            if let Some(ack) = receiver.receive(&fragment, now).unwrap() {
                                client.queue_reliable(&ack).unwrap();
                            }
                        }
                    }
                }
                while let Some(packet) = client.poll_send(now).unwrap() {
                    for delivery in server.receive(&packet, now).unwrap() {
                        let Delivery::Reliable(ack) = delivery else {
                            panic!()
                        };
                        sender.acknowledge(&ack).unwrap();
                    }
                }
                if sender.awaiting.is_none() {
                    break;
                }
                now += 0.05;
            }
            assert!(sender.awaiting.is_none());
            assert_eq!(receiver.replica().tick(), Some(tick));
        }
        assert_eq!(receiver.replica().get(a, 0), Some(b"changed".as_slice()));
        assert_eq!(receiver.replica().get(b, 63).unwrap().len(), 4096);
        assert!(server.stats().retransmissions > 0);
    }
}
