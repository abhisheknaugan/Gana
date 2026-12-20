use crate::{
    DatagramPeer, Delivery, FragmentAssembler, Fragmenter, ReplicaStore, ReplicationDelta,
    ReplicationSender, ReplicationWorld,
};

#[test]
fn fragmented_snapshot_survives_packet_loss_and_reordering() {
    let mut world = ReplicationWorld::default();
    let entity = world.spawn().unwrap();
    for component in 0..4 {
        world
            .set(entity, component, &vec![component as u8; 4096])
            .unwrap();
    }
    let mut sender = ReplicationSender::default();
    let encoded = sender.snapshot(&world, 7).unwrap().encode().unwrap();
    let mut server = DatagramPeer::new(123).unwrap();
    let mut client = DatagramPeer::new(123).unwrap();
    for part in Fragmenter::new(7, &encoded).unwrap() {
        server.queue_reliable(&part).unwrap();
    }
    let mut assembler = FragmentAssembler::default();
    let mut replica = ReplicaStore::default();
    let mut packets = 0;
    let mut acknowledgements = 0;
    for tick in 0..200 {
        let now = f64::from(tick) * 0.05;
        let mut outbound = Vec::new();
        while let Some(packet) = server.poll_send(now).unwrap() {
            packets += 1;
            if packets % 5 != 0 {
                outbound.push(packet);
            }
        }
        for packet in outbound.into_iter().rev() {
            for delivery in client.receive(&packet, now).unwrap() {
                let Delivery::Reliable(part) = delivery else {
                    panic!("Unexpected delivery")
                };
                if let Some(data) = assembler.push(&part, now).unwrap() {
                    replica
                        .apply(&ReplicationDelta::decode(&data).unwrap())
                        .unwrap();
                    client.queue_reliable(&7_u64.to_le_bytes()).unwrap();
                }
            }
        }
        while let Some(packet) = client.poll_send(now).unwrap() {
            acknowledgements += 1;
            if acknowledgements % 4 == 0 {
                continue;
            }
            for delivery in server.receive(&packet, now).unwrap() {
                if let Delivery::Reliable(data) = delivery {
                    sender
                        .acknowledge(u64::from_le_bytes(data.try_into().unwrap()))
                        .unwrap();
                }
            }
        }
        if replica.tick() == Some(7)
            && server.pending_reliable() == 0
            && client.pending_reliable() == 0
        {
            break;
        }
    }
    assert_eq!(replica.get(entity, 3).unwrap(), vec![3; 4096]);
    assert_eq!(server.pending_reliable(), 0);
    assert!(server.stats().retransmissions > 0);
}
