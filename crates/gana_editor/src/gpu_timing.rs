//! Nonblocking OpenGL timestamp queries for the Windows viewport.
const SLOTS: usize = 6;

fn elapsed_ns(start: u64, end: u64, bits: u32) -> u64 {
    let mask = if bits >= 64 {
        u64::MAX
    } else {
        (1u64 << bits) - 1
    };
    end.wrapping_sub(start) & mask
}

fn free_slot(pending: &[Option<u64>; SLOTS], start: usize) -> Option<usize> {
    (0..SLOTS)
        .map(|n| (start + n) % SLOTS)
        .find(|&i| pending[i].is_none())
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuSample {
    pub world_ms: f64,
    pub post_ms: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Status {
    Unavailable,
    Pending,
    Ready(GpuSample),
}

#[cfg(windows)]
mod gl {
    use super::*;
    use crate::native::{glGetString, wglGetProcAddress};
    use std::{cell::RefCell, ffi::c_void};

    type Gen = unsafe extern "system" fn(i32, *mut u32);
    type Delete = unsafe extern "system" fn(i32, *const u32);
    type Counter = unsafe extern "system" fn(u32, u32);
    type Query = unsafe extern "system" fn(u32, u32, *mut i32);
    type Result32 = unsafe extern "system" fn(u32, u32, *mut i32);
    type Result64 = unsafe extern "system" fn(u32, u32, *mut u64);
    const TIMESTAMP: u32 = 0x8e28;
    const COUNTER_BITS: u32 = 0x8864;
    const AVAILABLE: u32 = 0x8867;
    const RESULT: u32 = 0x8866;

    struct Timer {
        ids: [[u32; 3]; SLOTS],
        delete: Delete,
        counter: Counter,
        available: Result32,
        result: Result64,
        bits: u32,
        pending: [Option<u64>; SLOTS],
        cursor: usize,
        active: Option<usize>,
        sequence: u64,
        latest_sequence: u64,
        latest: Option<GpuSample>,
    }

    unsafe fn load() -> Option<Timer> {
        // Timestamp queries are core in OpenGL 3.3. Some drivers expose
        // function pointers even when the current context lacks support.
        let version = glGetString(0x1f02);
        if version.is_null() {
            return None;
        }
        let version = std::ffi::CStr::from_ptr(version.cast()).to_str().ok()?;
        let mut parts = version.split(['.', ' ']);
        let major = parts.next()?.parse::<u32>().ok()?;
        let minor = parts.next()?.parse::<u32>().ok()?;
        if (major, minor) < (3, 3) {
            return None;
        }
        macro_rules! proc {
            ($name:literal, $ty:ty) => {{
                let p = wglGetProcAddress(concat!($name, "\0").as_ptr());
                if p.is_null() || p as usize <= 3 || p as usize == usize::MAX {
                    return None;
                }
                std::mem::transmute::<*const c_void, $ty>(p)
            }};
        }
        let gen = proc!("glGenQueries", Gen);
        let delete = proc!("glDeleteQueries", Delete);
        let counter = proc!("glQueryCounter", Counter);
        let query = proc!("glGetQueryiv", Query);
        let available = proc!("glGetQueryObjectiv", Result32);
        let result = proc!("glGetQueryObjectui64v", Result64);
        let mut bits = 0;
        query(TIMESTAMP, COUNTER_BITS, &mut bits);
        if !(1..=64).contains(&bits) {
            return None;
        }
        let mut ids = [[0; 3]; SLOTS];
        gen((SLOTS * 3) as i32, ids.as_mut_ptr().cast());
        if ids.iter().flatten().any(|&id| id == 0) {
            delete((SLOTS * 3) as i32, ids.as_ptr().cast());
            return None;
        }
        Some(Timer {
            ids,
            delete,
            counter,
            available,
            result,
            bits: bits as u32,
            pending: [None; SLOTS],
            cursor: 0,
            active: None,
            sequence: 0,
            latest_sequence: 0,
            latest: None,
        })
    }

    impl Timer {
        unsafe fn poll(&mut self) {
            for i in 0..SLOTS {
                let Some(sequence) = self.pending[i] else {
                    continue;
                };
                let mut ready = 0;
                (self.available)(self.ids[i][2], AVAILABLE, &mut ready);
                if ready == 0 {
                    continue;
                }
                let mut ticks = [0u64; 3];
                for (id, tick) in self.ids[i].into_iter().zip(ticks.iter_mut()) {
                    (self.result)(id, RESULT, tick);
                }
                if sequence >= self.latest_sequence {
                    self.latest_sequence = sequence;
                    self.latest = Some(GpuSample {
                        world_ms: elapsed_ns(ticks[0], ticks[1], self.bits) as f64 / 1_000_000.,
                        post_ms: elapsed_ns(ticks[1], ticks[2], self.bits) as f64 / 1_000_000.,
                    });
                }
                self.pending[i] = None;
            }
        }
    }

    thread_local! {
        static TIMER: RefCell<Option<Option<Timer>>> = const { RefCell::new(None) };
    }

    pub fn begin() {
        TIMER.with(|cell| unsafe {
            let mut state = cell.borrow_mut();
            let Some(timer) = state.get_or_insert_with(|| load()).as_mut() else {
                return;
            };
            timer.poll();
            if timer.active.is_some() {
                return;
            }
            if let Some(i) = free_slot(&timer.pending, timer.cursor) {
                timer.active = Some(i);
                (timer.counter)(timer.ids[i][0], TIMESTAMP);
            }
        });
    }
    pub fn world_end() {
        TIMER.with(|cell| unsafe {
            if let Some(Some(timer)) = cell.borrow_mut().as_mut() {
                if let Some(i) = timer.active {
                    (timer.counter)(timer.ids[i][1], TIMESTAMP);
                }
            }
        });
    }
    pub fn end() {
        TIMER.with(|cell| unsafe {
            if let Some(Some(timer)) = cell.borrow_mut().as_mut() {
                if let Some(i) = timer.active.take() {
                    (timer.counter)(timer.ids[i][2], TIMESTAMP);
                    timer.sequence = timer.sequence.wrapping_add(1);
                    timer.pending[i] = Some(timer.sequence);
                    timer.cursor = (i + 1) % SLOTS;
                }
            }
        });
    }
    pub fn status() -> Status {
        TIMER.with(|cell| match cell.borrow().as_ref() {
            Some(Some(timer)) => timer.latest.map_or(Status::Pending, Status::Ready),
            Some(None) => Status::Unavailable,
            None => Status::Pending,
        })
    }
    /// Return the sequence with the latest completed sample so consumers can
    /// avoid feeding the same delayed GPU result into a controller twice.
    pub fn sample() -> Option<(u64, GpuSample)> {
        TIMER.with(|cell| match cell.borrow().as_ref() {
            Some(Some(timer)) => timer.latest.map(|sample| (timer.latest_sequence, sample)),
            _ => None,
        })
    }
    /// Call only while the owning OpenGL context is current.
    pub fn shutdown() {
        TIMER.with(|cell| unsafe {
            if let Some(Some(timer)) = cell.borrow_mut().take() {
                (timer.delete)((SLOTS * 3) as i32, timer.ids.as_ptr().cast());
            }
        });
    }
}

#[cfg(windows)]
pub use gl::{begin, end, sample, shutdown, status, world_end};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timestamp_difference_handles_counter_wrap() {
        assert_eq!(elapsed_ns(100, 250, 32), 150);
        assert_eq!(elapsed_ns(250, 5, 8), 11);
        assert_eq!(elapsed_ns(u64::MAX - 2, 4, 64), 7);
    }
    #[test]
    fn ring_never_reuses_pending_queries() {
        let mut slots = [Some(1); SLOTS];
        assert_eq!(free_slot(&slots, 0), None);
        slots[2] = None;
        assert_eq!(free_slot(&slots, 4), Some(2));
    }
}
