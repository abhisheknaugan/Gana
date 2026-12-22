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

#[test]
fn predicted_player_reconciles_over_udp_server() {
    use crate::DatagramSocket;
    use crate::{
        Character, InputFrame, NetworkInput, PlayerAuthority, PlayerPrediction, PlayerSnapshot,
        ServerPeers, SessionEvent, SessionSettings,
    };
    use gana_core::Scene;
    use std::time::{Duration, Instant};

    let scene = Scene::default();
    let step = |character: &Character, frame: &InputFrame| {
        let mut next = character.clone();
        next.step(&scene, *frame, 1. / 60.)?;
        Ok(next)
    };
    let mut prediction = PlayerPrediction::new(Character::new([0.; 3]).unwrap(), 8).unwrap();
    let frame = InputFrame {
        movement: [0.3, 0.4],
        ..Default::default()
    };
    let inputs = [
        prediction.predict(frame, step).unwrap(),
        prediction.predict(frame, step).unwrap(),
    ];
    let mut authority = PlayerAuthority::new(&scene, [0.; 3], 2).unwrap();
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
    let mut client = DatagramPeer::new(42).unwrap();
    for input in inputs {
        client.queue_reliable(&input.encode().unwrap()).unwrap();
    }
    while let Some(packet) = client.poll_send(0.).unwrap() {
        socket.send(&packet, address).unwrap();
    }
    let start = Instant::now();
    let deadline = start + Duration::from_secs(5);
    let mut received = Vec::new();
    while received.len() < 2 && Instant::now() < deadline {
        for (sender, delivery) in server.poll(start.elapsed().as_secs_f64()).unwrap().messages {
            assert_eq!(sender, key);
            let Delivery::Reliable(data) = delivery else {
                panic!()
            };
            received.push(NetworkInput::decode(&data).unwrap());
        }
        std::thread::yield_now();
    }
    assert_eq!(received.len(), 2);
    let mut buffer = [0u8; 2048];
    for (index, input) in received.into_iter().enumerate() {
        authority.receive(input).unwrap();
        let state = authority.tick().unwrap();
        server
            .queue_reliable(key, &PlayerSnapshot::from(&state).encode().unwrap())
            .unwrap();
        let mut snapshot = None;
        while snapshot.is_none() && Instant::now() < deadline {
            let now = start.elapsed().as_secs_f64();
            server.poll(now).unwrap();
            while let Some((n, _)) = socket.receive(&mut buffer).unwrap() {
                for delivery in client.receive(&buffer[..n], now).unwrap() {
                    let Delivery::Reliable(data) = delivery else {
                        panic!()
                    };
                    snapshot = Some(PlayerSnapshot::decode(&data).unwrap());
                }
            }
            while let Some(packet) = client.poll_send(now).unwrap() {
                socket.send(&packet, address).unwrap();
            }
            std::thread::yield_now();
        }
        assert_eq!(
            prediction
                .reconcile(snapshot.expect("snapshot delivery"), step)
                .unwrap(),
            1 - index
        );
    }
    assert_eq!(prediction.pending(), 0);
    assert_eq!(prediction.character(), &authority.state().character);
    assert!(start.elapsed() < Duration::from_secs(5));
}
