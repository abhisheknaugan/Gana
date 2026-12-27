//! Nonblocking GPU timestamps for a pass inside the frame elapsed query.
const SLOTS: usize = 6;
const TIMESTAMP: u32 = 0x8e28;
const COUNTER_BITS: u32 = 0x8864;
const AVAILABLE: u32 = 0x8867;
const RESULT: u32 = 0x8866;

#[derive(Clone, Copy)]
pub(crate) struct TimestampApi {
    pub gen: unsafe extern "system" fn(i32, *mut u32),
    pub delete: unsafe extern "system" fn(i32, *const u32),
    pub counter: unsafe extern "system" fn(u32, u32),
    pub query: unsafe extern "system" fn(u32, u32, *mut i32),
    pub available: unsafe extern "system" fn(u32, u32, *mut u32),
    pub result: unsafe extern "system" fn(u32, u32, *mut u64),
    pub error: unsafe extern "system" fn() -> u32,
}

pub(crate) struct PassTimer {
    api: TimestampApi,
    ids: [[u32; 2]; SLOTS],
    bits: u32,
    pending: [Option<u64>; SLOTS],
    active: Option<(usize, u64)>,
    cursor: usize,
}

fn elapsed(start: u64, end: u64, bits: u32) -> u64 {
    let mask = if bits == 64 {
        u64::MAX
    } else {
        (1u64 << bits) - 1
    };
    end.wrapping_sub(start) & mask
}

impl PassTimer {
    /// The owning context must remain current through destruction.
    pub(crate) unsafe fn new(api: TimestampApi) -> Option<Self> {
        let mut bits = 0;
        unsafe { (api.query)(TIMESTAMP, COUNTER_BITS, &mut bits) };
        if unsafe { (api.error)() } != 0 || !(1..=64).contains(&bits) {
            return None;
        }
        let mut ids = [[0; 2]; SLOTS];
        unsafe { (api.gen)((SLOTS * 2) as i32, ids.as_mut_ptr().cast()) };
        if unsafe { (api.error)() } != 0 || ids.iter().flatten().any(|&id| id == 0) {
            unsafe { (api.delete)((SLOTS * 2) as i32, ids.as_ptr().cast()) };
            return None;
        }
        Some(Self {
            api,
            ids,
            bits: bits as u32,
            pending: [None; SLOTS],
            active: None,
            cursor: 0,
        })
    }

    pub(crate) fn begin(&mut self, frame: u64) -> Result<bool, String> {
        if self.active.is_some() {
            return Err("GPU pass timer already active".into());
        }
        let Some(slot) = (0..SLOTS)
            .map(|i| (self.cursor + i) % SLOTS)
            .find(|&i| self.pending[i].is_none())
        else {
            return Ok(false);
        };
        unsafe { (self.api.counter)(self.ids[slot][0], TIMESTAMP) };
        let error = unsafe { (self.api.error)() };
        if error != 0 {
            return Err(format!("GPU pass timestamp failed, OpenGL error {error}"));
        }
        self.active = Some((slot, frame));
        Ok(true)
    }

    pub(crate) fn end(&mut self) -> Result<(), String> {
        let (slot, frame) = self.active.take().ok_or("GPU pass timer was not started")?;
        unsafe { (self.api.counter)(self.ids[slot][1], TIMESTAMP) };
        let error = unsafe { (self.api.error)() };
        if error != 0 {
            return Err(format!("GPU pass timestamp failed, OpenGL error {error}"));
        }
        self.pending[slot] = Some(frame);
        self.cursor = (slot + 1) % SLOTS;
        Ok(())
    }

    pub(crate) fn poll(&mut self) -> Result<Vec<(u64, u64)>, String> {
        let mut samples = Vec::new();
        for (slot, pending) in self.pending.iter_mut().enumerate() {
            let Some(frame) = *pending else { continue };
            let mut ready = 0;
            unsafe { (self.api.available)(self.ids[slot][1], AVAILABLE, &mut ready) };
            if ready == 0 {
                continue;
            }
            let mut ticks = [0; 2];
            for (id, tick) in self.ids[slot].into_iter().zip(&mut ticks) {
                unsafe { (self.api.result)(id, RESULT, tick) };
            }
            samples.push((frame, elapsed(ticks[0], ticks[1], self.bits)));
            *pending = None;
        }
        let error = unsafe { (self.api.error)() };
        if error != 0 {
            return Err(format!("GPU pass polling failed, OpenGL error {error}"));
        }
        Ok(samples)
    }

    pub(crate) fn pending(&self) -> bool {
        self.pending.iter().any(Option::is_some)
    }
}

impl Drop for PassTimer {
    fn drop(&mut self) {
        unsafe { (self.api.delete)((SLOTS * 2) as i32, self.ids.as_ptr().cast()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_difference_handles_counter_wrap() {
        assert_eq!(elapsed(250, 4, 8), 10);
        assert_eq!(elapsed(u64::MAX - 2, 3, 64), 6);
    }
}
