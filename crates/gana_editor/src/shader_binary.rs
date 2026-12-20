//! Optional OpenGL program binary cache. Compilation remains the fallback.
use crate::{native::*, shader_cache};
use std::{
    ffi::{c_void, CStr},
    path::PathBuf,
};

type GetBinary = unsafe extern "system" fn(u32, i32, *mut i32, *mut u32, *mut c_void);
type SetBinary = unsafe extern "system" fn(u32, u32, *const c_void, i32);
type Parameter = unsafe extern "system" fn(u32, u32, i32);
type ProgramIv = unsafe extern "system" fn(u32, u32, *mut i32);

pub struct BinaryCache {
    dir: PathBuf,
    key: u64,
    get: GetBinary,
    set: SetBinary,
    parameter: Parameter,
}

unsafe fn proc_address(name: &[u8]) -> Option<*const c_void> {
    let p = wglGetProcAddress(name.as_ptr());
    (!p.is_null() && p as usize > 3 && p as usize != usize::MAX).then_some(p)
}

impl BinaryCache {
    pub unsafe fn new(vertex: &str, fragment: &str, instanced: bool) -> Option<Self> {
        let mut formats = 0;
        glGetIntegerv(0x87fe, &mut formats);
        if formats <= 0 {
            return None;
        }
        let driver = |name| {
            let p = glGetString(name);
            if p.is_null() {
                None
            } else {
                Some(CStr::from_ptr(p.cast()).to_bytes().to_vec())
            }
        };
        let vendor = driver(0x1f00)?;
        let renderer = driver(0x1f01)?;
        let version = driver(0x1f02)?;
        let shading = driver(0x8b8c)?;
        let key = shader_cache::fingerprint(&[
            b"gana-program-bindings-v1",
            &vendor,
            &renderer,
            &version,
            &shading,
            vertex.as_bytes(),
            fragment.as_bytes(),
            &[u8::from(instanced)],
        ]);
        Some(Self {
            dir: shader_cache::directory()?,
            key,
            get: std::mem::transmute::<*const c_void, GetBinary>(proc_address(
                b"glGetProgramBinary\0",
            )?),
            set: std::mem::transmute::<*const c_void, SetBinary>(proc_address(
                b"glProgramBinary\0",
            )?),
            parameter: std::mem::transmute::<*const c_void, Parameter>(proc_address(
                b"glProgramParameteri\0",
            )?),
        })
    }

    pub unsafe fn load(&self, program: u32, iv: ProgramIv) -> bool {
        let Some((format, binary)) = shader_cache::load(&self.dir, self.key) else {
            return false;
        };
        (self.set)(program, format, binary.as_ptr().cast(), binary.len() as i32);
        let mut linked = 0;
        iv(program, 0x8b82, &mut linked);
        if std::env::var_os("GANA_SHADER_CACHE_TRACE").is_some() {
            eprintln!("Cached program accepted: {}", linked != 0);
        }
        linked != 0
    }

    pub unsafe fn hint(&self, program: u32) {
        (self.parameter)(program, 0x8257, 1);
    }

    pub unsafe fn save(&self, program: u32, iv: ProgramIv) {
        let mut len = 0;
        iv(program, 0x8741, &mut len);
        if !(1..=8 * 1024 * 1024).contains(&len) {
            return;
        }
        let mut bytes = vec![0u8; len as usize];
        let mut written = 0;
        let mut format = 0;
        (self.get)(
            program,
            len,
            &mut written,
            &mut format,
            bytes.as_mut_ptr().cast(),
        );
        if written > 0 && written <= len {
            let _ = shader_cache::store(&self.dir, self.key, format, &bytes[..written as usize]);
        }
    }
}
