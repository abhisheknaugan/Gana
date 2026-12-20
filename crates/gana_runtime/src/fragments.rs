use std::collections::{BTreeMap, VecDeque};

const CHUNK: usize = 1100;
const HEADER: usize = 18;
const MAX_MESSAGE: usize = 24 * 1024 * 1024;
const MAX_BUFFERED: usize = 48 * 1024 * 1024;

pub struct Fragmenter<'a> {
    id: u64,
    data: &'a [u8],
    index: usize,
}
impl<'a> Fragmenter<'a> {
    pub fn new(id: u64, data: &'a [u8]) -> Result<Self, String> {
        if id == 0 || data.len() > MAX_MESSAGE {
            return Err("Invalid fragmented message".into());
        }
        Ok(Self { id, data, index: 0 })
    }
}
impl Iterator for Fragmenter<'_> {
    type Item = Vec<u8>;
    fn next(&mut self) -> Option<Self::Item> {
        let count = self.data.len().max(1).div_ceil(CHUNK);
        if self.index >= count {
            return None;
        }
        let start = self.index * CHUNK;
        let end = (start + CHUNK).min(self.data.len());
        let mut out = Vec::with_capacity(HEADER + end - start);
        out.extend(b"GFR1");
        out.extend(self.id.to_le_bytes());
        out.extend((self.data.len() as u32).to_le_bytes());
        out.extend((self.index as u16).to_le_bytes());
        out.extend(&self.data[start..end]);
        self.index += 1;
        Some(out)
    }
}

struct Assembly {
    data: Vec<u8>,
    received: Vec<bool>,
    remaining: usize,
    updated: f64,
}
/// Bounded reassembly for reordered fragments from one peer.
#[derive(Default)]
pub struct FragmentAssembler {
    pending: BTreeMap<u64, Assembly>,
    completed: VecDeque<(u64, f64)>,
    last_time: f64,
}
impl FragmentAssembler {
    pub fn push(&mut self, bytes: &[u8], now: f64) -> Result<Option<Vec<u8>>, String> {
        if !now.is_finite()
            || now < self.last_time
            || bytes.len() < HEADER
            || &bytes[..4] != b"GFR1"
        {
            return Err("Invalid fragment".into());
        }
        let id = u64::from_le_bytes(bytes[4..12].try_into().unwrap());
        let size = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let index = u16::from_le_bytes(bytes[16..18].try_into().unwrap()) as usize;
        let count = size.max(1).div_ceil(CHUNK);
        if id == 0 || size > MAX_MESSAGE || index >= count {
            return Err("Invalid fragment index".into());
        }
        let start = index * CHUNK;
        let end = (start + CHUNK).min(size);
        let payload = &bytes[HEADER..];
        if payload.len() != end - start {
            return Err("Invalid fragment size".into());
        }
        self.last_time = now;
        self.pending.retain(|_, a| now - a.updated <= 10.);
        self.completed.retain(|(_, t)| now - *t <= 10.);
        if self.completed.iter().any(|(seen, _)| *seen == id) {
            return Ok(None);
        }
        if !self.pending.contains_key(&id) {
            let allocated = self.pending.values().map(|a| a.data.len()).sum::<usize>();
            if self.pending.len() >= 4 || allocated + size > MAX_BUFFERED {
                return Err("Fragment buffer full".into());
            }
            self.pending.insert(
                id,
                Assembly {
                    data: vec![0; size],
                    received: vec![false; count],
                    remaining: count,
                    updated: now,
                },
            );
        }
        let assembly = self.pending.get_mut(&id).unwrap();
        if assembly.data.len() != size {
            return Err("Fragment message size changed".into());
        }
        if assembly.received[index] {
            if assembly.data[start..end] != *payload {
                return Err("Conflicting duplicate fragment".into());
            }
            return Ok(None);
        }
        assembly.data[start..end].copy_from_slice(payload);
        assembly.received[index] = true;
        assembly.remaining -= 1;
        assembly.updated = now;
        if assembly.remaining != 0 {
            return Ok(None);
        }
        let result = self.pending.remove(&id).unwrap().data;
        self.completed.push_back((id, now));
        if self.completed.len() > 64 {
            self.completed.pop_front();
        }
        Ok(Some(result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn assembles_out_of_order_and_ignores_duplicates() {
        let data: Vec<u8> = (0..3000).map(|i| (i % 251) as u8).collect();
        let parts: Vec<_> = Fragmenter::new(1, &data).unwrap().collect();
        let mut a = FragmentAssembler::default();
        assert!(a.push(&parts[2], 0.).unwrap().is_none());
        assert!(a.push(&parts[2], 0.).unwrap().is_none());
        assert!(a.push(&parts[0], 0.).unwrap().is_none());
        assert_eq!(a.push(&parts[1], 0.).unwrap(), Some(data));
        assert!(a.push(&parts[1], 0.).unwrap().is_none());
    }
}
