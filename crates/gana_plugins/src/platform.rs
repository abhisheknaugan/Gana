use std::{ffi::c_void, path::Path};

#[cfg(windows)]
mod imp {
    use super::*;
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryW(path: *const u16) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
        fn FreeLibrary(module: *mut c_void) -> i32;
    }
    pub struct Library(*mut c_void);
    impl Library {
        pub unsafe fn open(path: &Path) -> Result<Self, String> {
            let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
            if wide.contains(&0) {
                return Err("Invalid plugin path".into());
            }
            wide.push(0);
            let handle = LoadLibraryW(wide.as_ptr());
            if handle.is_null() {
                return Err(std::io::Error::last_os_error().to_string());
            }
            Ok(Self(handle))
        }
        pub unsafe fn symbol(&self, name: &[u8]) -> Result<*mut c_void, String> {
            let symbol = GetProcAddress(self.0, name.as_ptr());
            if symbol.is_null() {
                return Err(std::io::Error::last_os_error().to_string());
            }
            Ok(symbol)
        }
    }
    impl Drop for Library {
        fn drop(&mut self) {
            unsafe {
                FreeLibrary(self.0);
            }
        }
    }
}
#[cfg(unix)]
mod imp {
    use super::*;
    use std::{
        ffi::{c_char, CStr, CString},
        os::unix::ffi::OsStrExt,
    };
    #[cfg_attr(target_os = "linux", link(name = "dl"))]
    extern "C" {
        fn dlopen(path: *const c_char, flags: i32) -> *mut c_void;
        fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
        fn dlclose(handle: *mut c_void) -> i32;
        fn dlerror() -> *const c_char;
    }
    unsafe fn error() -> String {
        let p = dlerror();
        if p.is_null() {
            "Dynamic library error".into()
        } else {
            CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    }
    pub struct Library(*mut c_void);
    impl Library {
        pub unsafe fn open(path: &Path) -> Result<Self, String> {
            let path = CString::new(path.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
            let handle = dlopen(path.as_ptr(), 2);
            if handle.is_null() {
                return Err(error());
            }
            Ok(Self(handle))
        }
        pub unsafe fn symbol(&self, name: &[u8]) -> Result<*mut c_void, String> {
            let symbol = dlsym(self.0, name.as_ptr().cast());
            if symbol.is_null() {
                return Err(error());
            }
            Ok(symbol)
        }
    }
    impl Drop for Library {
        fn drop(&mut self) {
            unsafe {
                dlclose(self.0);
            }
        }
    }
}
pub use imp::Library;
