//! Nonblocking OpenGL elapsed-time queries for frame profiling.
use std::{collections::VecDeque, marker::PhantomData, rc::Rc};

#[derive(Clone, Copy)]
pub struct GlFrameTimerApi {
    pub gen_queries: unsafe extern "system" fn(i32, *mut u32),
    pub delete_queries: unsafe extern "system" fn(i32, *const u32),
    pub begin_query: unsafe extern "system" fn(u32, u32),
    pub end_query: unsafe extern "system" fn(u32),
    pub get_query_u32: unsafe extern "system" fn(u32, u32, *mut u32),
    pub get_query_u64: unsafe extern "system" fn(u32, u32, *mut u64),
    pub get_error: unsafe extern "system" fn() -> u32,
}

/// A small query ring. Polling never requests a result until it is available.
pub struct GlFrameTimer {
    api: GlFrameTimerApi,
    queries: [u32; 4],
    free: Vec<u32>,
    pending: VecDeque<(u32, u64)>,
    active: Option<(u32, u64)>,
    _thread: PhantomData<Rc<()>>,
}

impl GlFrameTimer {
    /// # Safety
    /// The API must belong to the current context, which must remain current
    /// on this thread through destruction. No other elapsed query may be active.
    pub unsafe fn new(api: GlFrameTimerApi) -> Result<Self, String> {
        let mut queries = [0; 4];
        unsafe { (api.gen_queries)(queries.len() as i32, queries.as_mut_ptr()) };
        let error = unsafe { (api.get_error)() };
        if queries.contains(&0) || error != 0 {
            unsafe { (api.delete_queries)(queries.len() as i32, queries.as_ptr()) };
            return Err(format!(
                "Could not allocate GPU timer queries, OpenGL error {error}"
            ));
        }
        Ok(Self {
            api,
            queries,
            free: queries.to_vec(),
            pending: VecDeque::new(),
            active: None,
            _thread: PhantomData,
        })
    }

    /// Return false when all slots are awaiting results. The caller can skip
    /// the GPU sample while continuing to render the frame.
    pub fn begin(&mut self, frame: u64) -> Result<bool, String> {
        if self.active.is_some() {
            return Err("GPU timer already active".into());
        }
        let Some(query) = self.free.pop() else {
            return Ok(false);
        };
        let previous_error = unsafe { (self.api.get_error)() };
        if previous_error != 0 {
            self.free.push(query);
            return Err(format!("Pending OpenGL error {previous_error}"));
        }
        unsafe { (self.api.begin_query)(0x88bf, query) }; // GL_TIME_ELAPSED
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            self.free.push(query);
            return Err(format!("GPU timer begin failed, OpenGL error {error}"));
        }
        self.active = Some((query, frame));
        Ok(true)
    }

    pub fn end(&mut self) -> Result<(), String> {
        let Some((query, frame)) = self.active.take() else {
            return Err("No active GPU timer".into());
        };
        unsafe { (self.api.end_query)(0x88bf) };
        self.pending.push_back((query, frame));
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            return Err(format!("GPU timer end failed, OpenGL error {error}"));
        }
        Ok(())
    }

    pub fn poll(&mut self) -> Result<Vec<(u64, u64)>, String> {
        let mut results = Vec::new();
        while let Some(&(query, frame)) = self.pending.front() {
            let mut available = 0;
            unsafe { (self.api.get_query_u32)(query, 0x8867, &mut available) }; // GL_QUERY_RESULT_AVAILABLE
            if available == 0 {
                break;
            }
            let mut nanos = 0;
            unsafe { (self.api.get_query_u64)(query, 0x8866, &mut nanos) }; // GL_QUERY_RESULT
            self.pending.pop_front();
            self.free.push(query);
            results.push((frame, nanos));
        }
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            return Err(format!("GPU timer poll failed, OpenGL error {error}"));
        }
        Ok(results)
    }

    pub fn pending(&self) -> usize {
        self.pending.len()
    }
}

impl Drop for GlFrameTimer {
    fn drop(&mut self) {
        unsafe {
            if self.active.is_some() {
                (self.api.end_query)(0x88bf);
            }
            (self.api.delete_queries)(self.queries.len() as i32, self.queries.as_ptr());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Mock {
        active: Option<u32>,
        ready: bool,
        reads: usize,
        deleted: usize,
    }
    thread_local! { static GL: RefCell<Mock> = RefCell::new(Mock::default()); }
    unsafe extern "system" fn gen(n: i32, out: *mut u32) {
        for i in 0..n {
            unsafe {
                *out.add(i as usize) = i as u32 + 1;
            }
        }
    }
    unsafe extern "system" fn delete(n: i32, _: *const u32) {
        GL.with(|s| s.borrow_mut().deleted += n as usize);
    }
    unsafe extern "system" fn begin(_: u32, query: u32) {
        GL.with(|s| {
            assert!(s.borrow_mut().active.replace(query).is_none());
        });
    }
    unsafe extern "system" fn end(_: u32) {
        GL.with(|s| {
            assert!(s.borrow_mut().active.take().is_some());
        });
    }
    unsafe extern "system" fn available(_: u32, _: u32, out: *mut u32) {
        GL.with(|s| unsafe {
            *out = u32::from(s.borrow().ready);
        });
    }
    unsafe extern "system" fn result(query: u32, _: u32, out: *mut u64) {
        GL.with(|s| {
            assert!(s.borrow().ready);
            s.borrow_mut().reads += 1;
        });
        unsafe {
            *out = u64::from(query) * 100;
        }
    }
    unsafe extern "system" fn error() -> u32 {
        0
    }

    #[test]
    fn ring_skips_unavailable_results_and_reuses_completed_queries() {
        GL.with(|s| *s.borrow_mut() = Mock::default());
        let api = GlFrameTimerApi {
            gen_queries: gen,
            delete_queries: delete,
            begin_query: begin,
            end_query: end,
            get_query_u32: available,
            get_query_u64: result,
            get_error: error,
        };
        let mut timer = unsafe { GlFrameTimer::new(api) }.unwrap();
        for frame in 0..4 {
            assert!(timer.begin(frame).unwrap());
            assert!(timer.begin(frame).is_err());
            timer.end().unwrap();
        }
        assert!(!timer.begin(4).unwrap());
        assert!(timer.poll().unwrap().is_empty());
        GL.with(|s| {
            assert_eq!(s.borrow().reads, 0);
            s.borrow_mut().ready = true;
        });
        let results = timer.poll().unwrap();
        assert_eq!(
            results.iter().map(|r| r.0).collect::<Vec<_>>(),
            [0, 1, 2, 3]
        );
        assert_eq!(timer.pending(), 0);
        assert!(timer.begin(4).unwrap());
        drop(timer);
        GL.with(|s| {
            assert!(s.borrow().active.is_none());
            assert_eq!(s.borrow().deleted, 4);
        });
    }
}
