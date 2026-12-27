//! Opt-in, context-thread OpenGL upload submission accounting.
use std::{cell::Cell, marker::PhantomData, rc::Rc, time::Instant};

#[derive(Clone, Copy, Debug)]
pub enum GlTransferKind {
    Mesh,
    Instance,
    Texture,
    Cluster,
}

/// CPU-side submission costs. Bytes are requested payloads, including failed
/// submissions. These counters exclude allocations without initial data.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GlTransferStats {
    /// Indexed by GlTransferKind in declaration order.
    pub calls: [u64; 4],
    pub bytes: [u64; 4],
    pub cpu_ns: [u64; 4],
}

thread_local! {
    static CAPTURE: Cell<Option<GlTransferStats>> = const { Cell::new(None) };
}

/// Captures uploads from the instrumented GL devices on this thread until
/// finished or dropped. Captures cannot be nested.
pub struct GlTransferCapture {
    active: bool,
    _thread: PhantomData<Rc<()>>,
}

impl GlTransferCapture {
    pub fn start() -> Result<Self, String> {
        CAPTURE.with(|slot| {
            if slot.get().is_some() {
                return Err("GL transfer capture already active".into());
            }
            slot.set(Some(GlTransferStats::default()));
            Ok(Self {
                active: true,
                _thread: PhantomData,
            })
        })
    }

    pub fn finish(mut self) -> GlTransferStats {
        self.active = false;
        CAPTURE.with(|slot| slot.take().unwrap_or_default())
    }
}

impl Drop for GlTransferCapture {
    fn drop(&mut self) {
        if self.active {
            CAPTURE.with(|slot| slot.set(None));
        }
    }
}

pub(crate) fn measure_transfer<T>(
    kind: GlTransferKind,
    bytes: usize,
    work: impl FnOnce() -> T,
) -> T {
    if CAPTURE.with(|slot| slot.get().is_none()) {
        return work();
    }
    let start = Instant::now();
    let result = work();
    let elapsed = start.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64;
    CAPTURE.with(|slot| {
        if let Some(mut stats) = slot.get() {
            let i = kind as usize;
            stats.calls[i] = stats.calls[i].saturating_add(1);
            stats.bytes[i] = stats.bytes[i].saturating_add(bytes as u64);
            stats.cpu_ns[i] = stats.cpu_ns[i].saturating_add(elapsed);
            slot.set(Some(stats));
        }
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_is_scoped_and_counts_only_requested_transfers() {
        measure_transfer(GlTransferKind::Mesh, 99, || ());
        let capture = GlTransferCapture::start().unwrap();
        assert!(GlTransferCapture::start().is_err());
        measure_transfer(GlTransferKind::Mesh, 12, || ());
        measure_transfer(GlTransferKind::Texture, 24, || ());
        let stats = capture.finish();
        assert_eq!(stats.calls, [1, 0, 1, 0]);
        assert_eq!(stats.bytes, [12, 0, 24, 0]);
        drop(GlTransferCapture::start().unwrap());
        assert_eq!(GlTransferCapture::start().unwrap().finish().calls, [0; 4]);
    }
}
