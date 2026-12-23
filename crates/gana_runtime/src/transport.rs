use crate::NetworkStats;
use std::collections::{BTreeMap, VecDeque};
use std::net::{SocketAddr, UdpSocket};

const MAGIC: [u8; 4] = *b"GANA";
const VERSION: u8 = 1;
const HEADER: usize = 22;
const MAX_PAYLOAD: usize = 1150;
const WINDOW: usize = 256;
const RETRY_SECONDS: f64 = 0.15;
const MAX_ATTEMPTS: u16 = 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Ack = 0,
    Unreliable = 1,
    Reliable = 2,
}

struct Packet<'a> {
    session: u64,
    sequence: u16,
    ack: Option<(u16, u32)>,
    kind: Kind,
    message: u64,
    payload: &'a [u8],
}

fn decode(bytes: &[u8]) -> Result<Packet<'_>, String> {
    if bytes.len() < HEADER
        || bytes.len() > HEADER + 8 + MAX_PAYLOAD
        || bytes[..4] != MAGIC
        || bytes[4] != VERSION
    {
        return Err("Invalid network packet".into());
    }
    let flags = bytes[5];
    if flags & !7 != 0 {
        return Err("Invalid packet flags".into());
    }
    let kind = match flags & 3 {
        0 => Kind::Ack,
        1 => Kind::Unreliable,
        2 => Kind::Reliable,
        _ => return Err("Invalid packet kind".into()),
    };
    let session = u64::from_le_bytes(bytes[6..14].try_into().unwrap());
    let sequence = u16::from_le_bytes(bytes[14..16].try_into().unwrap());
    let ack_seq = u16::from_le_bytes(bytes[16..18].try_into().unwrap());
    let ack_bits = u32::from_le_bytes(bytes[18..22].try_into().unwrap());
    let ack = (flags & 4 != 0).then_some((ack_seq, ack_bits));
    let (message, payload) = if kind == Kind::Reliable {
        if bytes.len() < HEADER + 8 {
            return Err("Truncated reliable packet".into());
        }
        (
            u64::from_le_bytes(bytes[HEADER..HEADER + 8].try_into().unwrap()),
            &bytes[HEADER + 8..],
        )
    } else {
        (0, &bytes[HEADER..])
    };
    if payload.len() > MAX_PAYLOAD || (kind == Kind::Ack && !payload.is_empty()) {
        return Err("Invalid packet payload".into());
    }
    Ok(Packet {
        session,
        sequence,
        ack,
        kind,
        message,
        payload,
    })
}

fn newer(a: u16, b: u16) -> bool {
    let delta = a.wrapping_sub(b);
    delta != 0 && delta < 0x8000
}

#[derive(Default)]
struct ReceiveWindow {
    latest: Option<u16>,
    bits: u32,
}
impl ReceiveWindow {
    fn observe(&mut self, sequence: u16) -> bool {
        let Some(latest) = self.latest else {
            self.latest = Some(sequence);
            return true;
        };
        if sequence == latest {
            return false;
        }
        if newer(sequence, latest) {
            let distance = u32::from(sequence.wrapping_sub(latest));
            self.bits = if distance > 32 {
                0
            } else if distance == 32 {
                1 << 31
            } else {
                (self.bits << distance) | (1 << (distance - 1))
            };
            self.latest = Some(sequence);
            true
        } else {
            let distance = u32::from(latest.wrapping_sub(sequence));
            if distance == 0 || distance > 32 {
                return false;
            }
            let mask = 1 << (distance - 1);
            let fresh = self.bits & mask == 0;
            self.bits |= mask;
            fresh
        }
    }
    fn ack(&self) -> Option<(u16, u32)> {
        self.latest.map(|s| (s, self.bits))
    }
}
struct Pending {
    id: u64,
    data: Vec<u8>,
    last: Option<f64>,
    attempts: u16,
}
struct Sent {
    sequence: u16,
    message: u64,
    time: f64,
}

#[derive(Debug, PartialEq)]
pub enum Delivery {
    Unreliable(Vec<u8>),
    Reliable(Vec<u8>),
}

/// One peer's ordered reliable and best-effort channels over datagrams.
/// Session IDs separate sessions and do not authenticate peers.
pub struct DatagramPeer {
    session: u64,
    sequence: u16,
    receive: ReceiveWindow,
    next_send: u64,
    next_receive: u64,
    pending: VecDeque<Pending>,
    unreliable: VecDeque<Vec<u8>>,
    latest_unreliable: BTreeMap<u64, Vec<u8>>,
    sent: VecDeque<Sent>,
    reorder: BTreeMap<u64, Vec<u8>>,
    ack_dirty: bool,
    last_packet_fresh: bool,
    last_time: Option<f64>,
    failed: bool,
    stats: NetworkStats,
}
impl DatagramPeer {
    pub fn new(session: u64) -> Result<Self, String> {
        if session == 0 {
            return Err("Session ID must be nonzero".into());
        }
        Ok(Self {
            session,
            sequence: 0,
            receive: ReceiveWindow::default(),
            next_send: 0,
            next_receive: 0,
            pending: VecDeque::new(),
            unreliable: VecDeque::new(),
            latest_unreliable: BTreeMap::new(),
            sent: VecDeque::new(),
            reorder: BTreeMap::new(),
            ack_dirty: false,
            last_packet_fresh: false,
            last_time: None,
            failed: false,
            stats: NetworkStats::default(),
        })
    }
    /// Whether another reliable message can be queued without exceeding the window.
    pub fn reliable_available(&self) -> Result<bool, String> {
        if self.failed || self.next_send == u64::MAX {
            return Err("Reliable transport unavailable".into());
        }
        Ok(self.pending.len() < WINDOW
            && self
                .pending
                .front()
                .is_none_or(|p| self.next_send - p.id < WINDOW as u64))
    }
    pub fn queue_reliable(&mut self, data: &[u8]) -> Result<(), String> {
        if data.len() > MAX_PAYLOAD || !self.reliable_available()? {
            return Err("Reliable send queue unavailable".into());
        }
        let id = self.next_send;
        self.next_send = id.checked_add(1).ok_or("Message ID exhausted")?;
        self.pending.push_back(Pending {
            id,
            data: data.to_vec(),
            last: None,
            attempts: 0,
        });
        Ok(())
    }
    pub fn queue_unreliable(&mut self, data: &[u8]) -> Result<(), String> {
        if !self.unreliable_available() || data.len() > MAX_PAYLOAD {
            return Err("Unreliable send queue unavailable".into());
        }
        self.unreliable.push_back(data.to_vec());
        Ok(())
    }
    /// Whether another best-effort message can be queued.
    pub fn unreliable_available(&self) -> bool {
        !self.failed && self.unreliable.len() + self.latest_unreliable.len() < WINDOW
    }
    /// Replace an unsent best-effort message for this stream.
    pub fn queue_latest_unreliable(&mut self, stream: u64, data: &[u8]) -> Result<(), String> {
        if self.failed
            || data.len() > MAX_PAYLOAD
            || (!self.latest_unreliable.contains_key(&stream) && !self.unreliable_available())
        {
            return Err("Unreliable send queue unavailable".into());
        }
        self.latest_unreliable.insert(stream, data.to_vec());
        Ok(())
    }
    /// Discard unsent messages at or above a stream ID.
    pub fn discard_latest_unreliable_from(&mut self, first_stream: u64) {
        self.latest_unreliable
            .retain(|stream, _| *stream < first_stream);
    }
    fn time(&mut self, now: f64) -> Result<(), String> {
        if !now.is_finite() || now < 0. || self.last_time.is_some_and(|t| now < t) {
            return Err("Network time must be monotonic".into());
        }
        self.last_time = Some(now);
        Ok(())
    }
    fn encode(&mut self, kind: Kind, message: u64, data: &[u8]) -> (u16, Vec<u8>) {
        let seq = self.sequence;
        self.sequence = self.sequence.wrapping_add(1);
        let ack = self.receive.ack();
        let mut out = Vec::with_capacity(HEADER + 8 + data.len());
        out.extend(MAGIC);
        out.push(VERSION);
        out.push(kind as u8 | if ack.is_some() { 4 } else { 0 });
        out.extend(self.session.to_le_bytes());
        out.extend(seq.to_le_bytes());
        let (a, b) = ack.unwrap_or((0, 0));
        out.extend(a.to_le_bytes());
        out.extend(b.to_le_bytes());
        if kind == Kind::Reliable {
            out.extend(message.to_le_bytes());
        }
        out.extend(data);
        self.stats.packets_sent = self.stats.packets_sent.saturating_add(1);
        self.stats.bytes_sent = self.stats.bytes_sent.saturating_add(out.len() as u64);
        self.ack_dirty = false;
        (seq, out)
    }
    /// Produce at most one packet. Call repeatedly until this returns None.
    pub fn poll_send(&mut self, now: f64) -> Result<Option<Vec<u8>>, String> {
        self.time(now)?;
        if self.failed {
            return Err("Peer timed out".into());
        }
        if let Some(index) = self
            .pending
            .iter()
            .position(|p| p.last.is_none_or(|t| now - t >= RETRY_SECONDS))
        {
            if self.pending[index].attempts >= MAX_ATTEMPTS {
                self.failed = true;
                return Err("Reliable delivery timed out".into());
            }
            let p = &mut self.pending[index];
            p.last = Some(now);
            if p.attempts > 0 {
                self.stats.retransmissions = self.stats.retransmissions.saturating_add(1);
            }
            p.attempts += 1;
            let id = p.id;
            let data = p.data.clone();
            let (sequence, packet) = self.encode(Kind::Reliable, id, &data);
            self.sent.retain(|s| {
                s.sequence != sequence && now - s.time < RETRY_SECONDS * f64::from(MAX_ATTEMPTS + 1)
            });
            if self.sent.len() >= WINDOW * 4 {
                self.sent.pop_front();
            }
            self.sent.push_back(Sent {
                sequence,
                message: id,
                time: now,
            });
            return Ok(Some(packet));
        }
        if let Some((_, data)) = self.latest_unreliable.pop_first() {
            return Ok(Some(self.encode(Kind::Unreliable, 0, &data).1));
        }
        if let Some(data) = self.unreliable.pop_front() {
            return Ok(Some(self.encode(Kind::Unreliable, 0, &data).1));
        }
        if self.ack_dirty {
            return Ok(Some(self.encode(Kind::Ack, 0, &[]).1));
        }
        Ok(None)
    }
    /// Produce a control packet to keep an idle session alive.
    /// This packet carries acknowledgments but no application data.
    pub fn keepalive(&mut self, now: f64) -> Result<Vec<u8>, String> {
        self.time(now)?;
        if self.failed {
            return Err("Peer timed out".into());
        }
        Ok(self.encode(Kind::Ack, 0, &[]).1)
    }
    /// Whether the last successfully received datagram was new to the window.
    pub fn last_packet_fresh(&self) -> bool {
        self.last_packet_fresh
    }
    /// Validate and ingest a datagram. Reliable messages are returned in order.
    pub fn receive(&mut self, bytes: &[u8], now: f64) -> Result<Vec<Delivery>, String> {
        let packet = decode(bytes)?;
        if packet.session != self.session {
            return Err("Wrong network session".into());
        }
        if packet.kind == Kind::Reliable
            && packet.message >= self.next_receive
            && packet.message - self.next_receive >= WINDOW as u64
        {
            return Err("Reliable receive window exceeded".into());
        }
        self.time(now)?;
        self.stats.packets_received = self.stats.packets_received.saturating_add(1);
        self.stats.bytes_received = self.stats.bytes_received.saturating_add(bytes.len() as u64);
        if let Some((ack, bits)) = packet.ack {
            let acknowledged = |seq: u16| {
                let d = ack.wrapping_sub(seq);
                d == 0 || (d <= 32 && bits & (1 << (d - 1)) != 0)
            };
            if let Some(sample) = self.sent.iter().find(|s| {
                acknowledged(s.sequence)
                    && self
                        .pending
                        .iter()
                        .any(|p| p.id == s.message && p.attempts == 1)
            }) {
                let rtt = now - sample.time;
                self.stats.smoothed_rtt = Some(
                    self.stats
                        .smoothed_rtt
                        .map_or(rtt, |old| old * 0.875 + rtt * 0.125),
                );
            }
            let ids: Vec<_> = self
                .sent
                .iter()
                .filter(|s| acknowledged(s.sequence))
                .map(|s| s.message)
                .collect();
            self.pending.retain(|p| !ids.contains(&p.id));
            self.sent.retain(|s| !ids.contains(&s.message));
        }
        let fresh = self.receive.observe(packet.sequence);
        self.last_packet_fresh = fresh;
        if !fresh {
            self.stats.duplicate_packets = self.stats.duplicate_packets.saturating_add(1);
        }
        if packet.kind != Kind::Ack {
            self.ack_dirty = true;
        }
        if !fresh {
            return Ok(Vec::new());
        }
        let mut deliveries = Vec::new();
        match packet.kind {
            Kind::Ack => {}
            Kind::Unreliable => deliveries.push(Delivery::Unreliable(packet.payload.to_vec())),
            Kind::Reliable => {
                if packet.message < self.next_receive {
                    return Ok(deliveries);
                }
                if packet.message - self.next_receive >= WINDOW as u64 {
                    return Err("Reliable receive window exceeded".into());
                }
                self.reorder
                    .entry(packet.message)
                    .or_insert_with(|| packet.payload.to_vec());
                while let Some(data) = self.reorder.remove(&self.next_receive) {
                    deliveries.push(Delivery::Reliable(data));
                    self.next_receive = self
                        .next_receive
                        .checked_add(1)
                        .ok_or("Message ID exhausted")?;
                }
            }
        }
        Ok(deliveries)
    }
    pub fn pending_reliable(&self) -> usize {
        self.pending.len()
    }
    pub fn stats(&self) -> NetworkStats {
        NetworkStats {
            pending_reliable: self.pending.len(),
            ..self.stats
        }
    }
}

/// Nonblocking UDP socket. Peer/session routing remains with the caller.
pub struct DatagramSocket(UdpSocket);
impl DatagramSocket {
    pub fn bind(address: SocketAddr) -> std::io::Result<Self> {
        let socket = UdpSocket::bind(address)?;
        socket.set_nonblocking(true)?;
        Ok(Self(socket))
    }
    pub fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.0.local_addr()
    }
    pub fn send(&self, bytes: &[u8], address: SocketAddr) -> std::io::Result<usize> {
        if bytes.len() > HEADER + 8 + MAX_PAYLOAD {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Datagram exceeds limit",
            ));
        }
        self.0.send_to(bytes, address)
    }
    pub fn receive(&self, buffer: &mut [u8]) -> std::io::Result<Option<(usize, SocketAddr)>> {
        match self.0.recv_from(buffer) {
            Ok(v) => Ok(Some(v)),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn latest_unreliable_replaces_stale_data_even_when_full() {
        let mut sender = DatagramPeer::new(7).unwrap();
        let mut receiver = DatagramPeer::new(7).unwrap();
        sender.queue_latest_unreliable(0, b"old").unwrap();
        for _ in 1..WINDOW {
            sender.queue_unreliable(b"other").unwrap();
        }
        assert!(sender.queue_latest_unreliable(1, b"full").is_err());
        sender.queue_latest_unreliable(0, b"new").unwrap();
        let packet = sender.poll_send(0.).unwrap().unwrap();
        assert_eq!(
            receiver.receive(&packet, 0.).unwrap(),
            [Delivery::Unreliable(b"new".to_vec())]
        );
        let packet = sender.poll_send(0.).unwrap().unwrap();
        assert_eq!(
            receiver.receive(&packet, 0.).unwrap(),
            [Delivery::Unreliable(b"other".to_vec())]
        );
    }
    #[test]
    fn reliable_window_stops_growth_behind_a_missing_message() {
        let mut a = DatagramPeer::new(1).unwrap();
        for _ in 0..WINDOW {
            a.queue_reliable(b"x").unwrap();
        }
        assert!(a.queue_reliable(b"overflow").is_err());
        let mut b = DatagramPeer::new(1).unwrap();
        let first = a.poll_send(0.).unwrap().unwrap();
        let second = a.poll_send(0.).unwrap().unwrap();
        b.receive(&second, 0.).unwrap();
        let ack = b.poll_send(0.).unwrap().unwrap();
        a.receive(&ack, 0.).unwrap();
        assert!(a.queue_reliable(b"still blocked").is_err());
        b.receive(&first, 0.).unwrap();
        let ack = b.poll_send(0.).unwrap().unwrap();
        a.receive(&ack, 0.).unwrap();
        assert!(a.queue_reliable(b"now available").is_ok());
    }
    #[test]
    fn reliable_survives_loss_reordering_and_ack_loss() {
        let mut a = DatagramPeer::new(7).unwrap();
        let mut b = DatagramPeer::new(7).unwrap();
        a.queue_reliable(b"one").unwrap();
        a.queue_reliable(b"two").unwrap();
        let first = a.poll_send(0.).unwrap().unwrap();
        let second = a.poll_send(0.).unwrap().unwrap();
        assert!(b.receive(&second, 0.).unwrap().is_empty());
        assert_eq!(
            b.receive(&first, 0.).unwrap(),
            [
                Delivery::Reliable(b"one".to_vec()),
                Delivery::Reliable(b"two".to_vec())
            ]
        );
        let _lost_ack = b.poll_send(0.).unwrap().unwrap();
        let retry = a.poll_send(0.2).unwrap().unwrap();
        assert!(b.receive(&retry, 0.2).unwrap().is_empty());
        let ack = b.poll_send(0.2).unwrap().unwrap();
        a.receive(&ack, 0.2).unwrap();
        assert_eq!(a.pending_reliable(), 0);
    }
    #[test]
    fn receive_window_wraps_and_rejects_duplicates() {
        let mut window = ReceiveWindow::default();
        assert!(window.observe(65535));
        assert!(window.observe(0));
        assert!(!window.observe(65535));
        assert!(window.observe(65534));
        assert!(!window.observe(65534));
        assert_eq!(window.ack(), Some((0, 3)));
    }
    #[test]
    fn udp_loopback_and_invalid_session() {
        let a = DatagramSocket::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let b = DatagramSocket::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let mut peer = DatagramPeer::new(1).unwrap();
        peer.queue_unreliable(b"hello").unwrap();
        let packet = peer.poll_send(0.).unwrap().unwrap();
        a.send(&packet, b.local_addr().unwrap()).unwrap();
        let mut buf = [0; 2048];
        let mut received = None;
        for _ in 0..1000 {
            if let Some((n, _)) = b.receive(&mut buf).unwrap() {
                received = Some(n);
                break;
            }
            std::thread::yield_now();
        }
        let n = received.expect("loopback datagram");
        assert!(DatagramPeer::new(2)
            .unwrap()
            .receive(&buf[..n], 0.)
            .is_err());
        assert_eq!(
            DatagramPeer::new(1)
                .unwrap()
                .receive(&buf[..n], 0.)
                .unwrap(),
            [Delivery::Unreliable(b"hello".to_vec())]
        );
    }
}
