//! Scoped OpenGL blend and depth state for ordered scene passes.
use crate::GlScenePass;
use std::{marker::PhantomData, rc::Rc};

const DEPTH_TEST: u32 = 0x0b71;
const BLEND: u32 = 0x0be2;
const DEPTH_WRITEMASK: u32 = 0x0b72;
const BLEND_SRC_RGB: u32 = 0x80c9;
const BLEND_DST_RGB: u32 = 0x80c8;
const BLEND_SRC_ALPHA: u32 = 0x80cb;
const BLEND_DST_ALPHA: u32 = 0x80ca;
const BLEND_EQUATION_RGB: u32 = 0x8009;
const BLEND_EQUATION_ALPHA: u32 = 0x883d;
const FUNC_ADD: u32 = 0x8006;
const SRC_ALPHA: u32 = 0x0302;
const ONE_MINUS_SRC_ALPHA: u32 = 0x0303;
const ONE: u32 = 1;

#[derive(Clone, Copy)]
pub struct GlSceneStateApi {
    pub is_enabled: unsafe extern "system" fn(u32) -> u8,
    pub enable: unsafe extern "system" fn(u32),
    pub disable: unsafe extern "system" fn(u32),
    pub get_integer_v: unsafe extern "system" fn(u32, *mut i32),
    pub get_boolean_v: unsafe extern "system" fn(u32, *mut u8),
    pub depth_mask: unsafe extern "system" fn(u8),
    pub blend_func_separate: unsafe extern "system" fn(u32, u32, u32, u32),
    pub blend_equation_separate: unsafe extern "system" fn(u32, u32),
    pub get_error: unsafe extern "system" fn() -> u32,
}

/// Restores the captured state on drop, including on early returns. The GL
/// context must remain current on this thread until the guard is dropped.
pub struct GlSceneState {
    api: GlSceneStateApi,
    depth_test: bool,
    blend: bool,
    depth_write: u8,
    factors: [u32; 4],
    equations: [u32; 2],
    _thread: PhantomData<Rc<()>>,
}

impl GlSceneState {
    /// # Safety
    /// All functions must belong to the current context, which must stay current
    /// on this thread until the guard is dropped.
    pub unsafe fn capture(api: GlSceneStateApi) -> Result<Self, String> {
        let mut depth_write = 0;
        let mut factors = [0; 4];
        let mut equations = [0; 2];
        let (depth_test, blend) = unsafe {
            let depth_test = (api.is_enabled)(DEPTH_TEST) != 0;
            let blend = (api.is_enabled)(BLEND) != 0;
            (api.get_boolean_v)(DEPTH_WRITEMASK, &mut depth_write);
            for (key, value) in [
                BLEND_SRC_RGB,
                BLEND_DST_RGB,
                BLEND_SRC_ALPHA,
                BLEND_DST_ALPHA,
            ]
            .into_iter()
            .zip(&mut factors)
            {
                let mut result = 0;
                (api.get_integer_v)(key, &mut result);
                *value = result as u32;
            }
            for (key, value) in [BLEND_EQUATION_RGB, BLEND_EQUATION_ALPHA]
                .into_iter()
                .zip(&mut equations)
            {
                let mut result = 0;
                (api.get_integer_v)(key, &mut result);
                *value = result as u32;
            }
            (depth_test, blend)
        };
        let error = unsafe { (api.get_error)() };
        if error != 0 {
            return Err(format!("OpenGL scene state capture error 0x{error:04x}"));
        }
        Ok(Self {
            api,
            depth_test,
            blend,
            depth_write,
            factors,
            equations,
            _thread: PhantomData,
        })
    }

    pub fn apply(&mut self, pass: GlScenePass) -> Result<(), String> {
        unsafe {
            match pass {
                GlScenePass::Opaque => {
                    (self.api.enable)(DEPTH_TEST);
                    (self.api.disable)(BLEND);
                    (self.api.depth_mask)(1);
                }
                GlScenePass::Transparent => {
                    (self.api.enable)(DEPTH_TEST);
                    (self.api.enable)(BLEND);
                    (self.api.depth_mask)(0);
                    (self.api.blend_equation_separate)(FUNC_ADD, FUNC_ADD);
                    (self.api.blend_func_separate)(
                        SRC_ALPHA,
                        ONE_MINUS_SRC_ALPHA,
                        ONE,
                        ONE_MINUS_SRC_ALPHA,
                    );
                }
                GlScenePass::Restore => self.restore(),
            }
        }
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            return Err(format!("OpenGL scene state error 0x{error:04x}"));
        }
        Ok(())
    }

    fn restore(&self) {
        unsafe {
            for (key, enabled) in [(DEPTH_TEST, self.depth_test), (BLEND, self.blend)] {
                if enabled {
                    (self.api.enable)(key);
                } else {
                    (self.api.disable)(key);
                }
            }
            (self.api.depth_mask)(self.depth_write);
            let [sr, dr, sa, da] = self.factors;
            (self.api.blend_func_separate)(sr, dr, sa, da);
            (self.api.blend_equation_separate)(self.equations[0], self.equations[1]);
        }
    }
}

impl Drop for GlSceneState {
    fn drop(&mut self) {
        self.restore();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Clone, Debug, PartialEq, Eq)]
    struct State {
        depth: bool,
        blend: bool,
        mask: u8,
        factors: [u32; 4],
        equations: [u32; 2],
        error: u32,
    }
    thread_local! {
        static STATE: RefCell<State> = const { RefCell::new(State {
            depth: false, blend: true, mask: 0, factors: [1, 0, 2, 3], equations: [4, 5], error: 0,
        }) };
    }
    unsafe extern "system" fn enabled(key: u32) -> u8 {
        STATE.with(|s| {
            let s = s.borrow();
            u8::from(if key == DEPTH_TEST { s.depth } else { s.blend })
        })
    }
    unsafe extern "system" fn enable(key: u32) {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            if key == DEPTH_TEST {
                s.depth = true;
            } else {
                s.blend = true;
            }
        });
    }
    unsafe extern "system" fn disable(key: u32) {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            if key == DEPTH_TEST {
                s.depth = false;
            } else {
                s.blend = false;
            }
        });
    }
    unsafe extern "system" fn integer(key: u32, out: *mut i32) {
        let value = STATE.with(|s| {
            let s = s.borrow();
            match key {
                BLEND_SRC_RGB => s.factors[0],
                BLEND_DST_RGB => s.factors[1],
                BLEND_SRC_ALPHA => s.factors[2],
                BLEND_DST_ALPHA => s.factors[3],
                BLEND_EQUATION_RGB => s.equations[0],
                BLEND_EQUATION_ALPHA => s.equations[1],
                _ => 0,
            }
        });
        unsafe {
            *out = value as i32;
        }
    }
    unsafe extern "system" fn boolean(_: u32, out: *mut u8) {
        unsafe {
            *out = STATE.with(|s| s.borrow().mask);
        }
    }
    unsafe extern "system" fn mask(value: u8) {
        STATE.with(|s| s.borrow_mut().mask = value);
    }
    unsafe extern "system" fn factors(a: u32, b: u32, c: u32, d: u32) {
        STATE.with(|s| s.borrow_mut().factors = [a, b, c, d]);
    }
    unsafe extern "system" fn equations(a: u32, b: u32) {
        STATE.with(|s| s.borrow_mut().equations = [a, b]);
    }
    unsafe extern "system" fn error() -> u32 {
        STATE.with(|s| std::mem::take(&mut s.borrow_mut().error))
    }

    #[test]
    fn passes_restore_all_modified_state_on_drop_and_error() {
        let api = GlSceneStateApi {
            is_enabled: enabled,
            enable,
            disable,
            get_integer_v: integer,
            get_boolean_v: boolean,
            depth_mask: mask,
            blend_func_separate: factors,
            blend_equation_separate: equations,
            get_error: error,
        };
        let original = STATE.with(|s| s.borrow().clone());
        {
            let mut guard = unsafe { GlSceneState::capture(api) }.unwrap();
            guard.apply(GlScenePass::Opaque).unwrap();
            STATE.with(|s| {
                let s = s.borrow();
                assert!(s.depth && !s.blend && s.mask == 1);
            });
            guard.apply(GlScenePass::Transparent).unwrap();
            STATE.with(|s| {
                let s = s.borrow();
                assert!(s.depth && s.blend && s.mask == 0);
                assert_eq!(
                    s.factors,
                    [SRC_ALPHA, ONE_MINUS_SRC_ALPHA, ONE, ONE_MINUS_SRC_ALPHA]
                );
            });
            STATE.with(|s| s.borrow_mut().error = 0x0502);
            assert!(guard.apply(GlScenePass::Transparent).is_err());
        }
        assert_eq!(STATE.with(|s| s.borrow().clone()), original);
    }
}
