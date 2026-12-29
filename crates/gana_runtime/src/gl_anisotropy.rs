//! Optional hardware anisotropy for material textures.
const TEXTURE_2D: u32 = 0x0de1;
const MAX_ANISOTROPY: u32 = 0x84fe;
const INVALID_ENUM: u32 = 0x0500;

/// Context-local capability state. Do not share it across GL contexts.
#[derive(Debug, Clone, Copy)]
pub struct GlAnisotropy {
    requested: u16,
    supported: Option<bool>,
}

impl Default for GlAnisotropy {
    fn default() -> Self {
        Self::new(8)
    }
}

impl GlAnisotropy {
    /// A value of one or zero leaves the default isotropic filtering in place.
    pub const fn new(requested: u16) -> Self {
        Self {
            requested,
            supported: None,
        }
    }

    pub fn supported(&self) -> Option<bool> {
        self.supported
    }

    /// Apply to the currently bound material texture. The first call probes
    /// the extension on that texture. GL clamps requests to its supported limit.
    ///
    /// # Safety
    /// Both functions must belong to the current context. A 2D texture must
    /// be bound. The initial probe consumes the GL error state.
    pub unsafe fn apply(
        &mut self,
        set: unsafe extern "system" fn(u32, u32, i32),
        get_error: unsafe extern "system" fn() -> u32,
    ) -> Result<(), String> {
        if self.requested <= 1 || self.supported == Some(false) {
            return Ok(());
        }
        if self.supported == Some(true) {
            unsafe {
                set(TEXTURE_2D, MAX_ANISOTROPY, i32::from(self.requested));
            }
            return Ok(());
        }
        let pending = unsafe { get_error() };
        if pending != 0 {
            return Err(format!("Pending OpenGL error 0x{pending:04x}"));
        }
        unsafe {
            set(TEXTURE_2D, MAX_ANISOTROPY, i32::from(self.requested));
        }
        match unsafe { get_error() } {
            0 => self.supported = Some(true),
            INVALID_ENUM => self.supported = Some(false),
            error => return Err(format!("OpenGL anisotropy error 0x{error:04x}")),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        static ERROR: Cell<u32> = const { Cell::new(0) };
        static RESULT: Cell<u32> = const { Cell::new(0) };
        static CALLS: Cell<u32> = const { Cell::new(0) };
    }
    unsafe extern "system" fn set(target: u32, name: u32, value: i32) {
        assert_eq!((target, name, value), (TEXTURE_2D, MAX_ANISOTROPY, 8));
        CALLS.set(CALLS.get() + 1);
        ERROR.set(RESULT.get());
    }
    unsafe extern "system" fn error() -> u32 {
        ERROR.replace(0)
    }

    #[test]
    fn probes_once_and_falls_back_only_for_unsupported_enum() {
        for result in [0, INVALID_ENUM, 0x0505] {
            ERROR.set(0);
            RESULT.set(result);
            CALLS.set(0);
            let mut state = GlAnisotropy::default();
            let first = unsafe { state.apply(set, error) };
            assert_eq!(first.is_ok(), result != 0x0505);
            assert_eq!(
                state.supported(),
                match result {
                    0 => Some(true),
                    INVALID_ENUM => Some(false),
                    _ => None,
                }
            );
            ERROR.set(0);
            if result != 0x0505 {
                unsafe { state.apply(set, error) }.unwrap();
                assert_eq!(CALLS.get(), if result == 0 { 2 } else { 1 });
            }
        }
        ERROR.set(0x0502);
        CALLS.set(0);
        assert!(unsafe { GlAnisotropy::default().apply(set, error) }.is_err());
        assert_eq!(CALLS.get(), 0);
        ERROR.set(0);
        unsafe { GlAnisotropy::new(1).apply(set, error) }.unwrap();
        assert_eq!(CALLS.get(), 0);
    }
}
