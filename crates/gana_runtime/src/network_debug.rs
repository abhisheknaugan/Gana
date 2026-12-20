#[derive(Clone, Copy, Debug, Default)]
pub struct NetworkStats {
    pub packets_sent: u64,
    pub bytes_sent: u64,
    pub packets_received: u64,
    pub bytes_received: u64,
    pub duplicate_packets: u64,
    pub retransmissions: u64,
    pub smoothed_rtt: Option<f64>,
    pub pending_reliable: usize,
}
