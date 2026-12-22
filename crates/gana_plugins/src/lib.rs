//! Host for explicitly trusted native plugins. Plugins execute in the host process.
mod platform;
use gana_plugin_api::{
    EntryFn, HostApi, InitFn, InvokeFn, PluginDescriptor, ShutdownFn, ABI_VERSION, ENTRY_SYMBOL,
};
use std::{
    collections::{BTreeMap, VecDeque},
    ffi::c_void,
    marker::PhantomData,
    path::Path,
    rc::Rc,
};

#[derive(Default)]
struct HostState {
    logs: VecDeque<String>,
    commands: BTreeMap<u32, String>,
    registration_closed: bool,
}

unsafe fn text(ptr: *const u8, len: usize) -> Option<String> {
    if ptr.is_null() || len == 0 || len > 4096 {
        return None;
    }
    let bytes = std::slice::from_raw_parts(ptr, len);
    std::str::from_utf8(bytes).ok().map(str::to_owned)
}
unsafe extern "C" fn log(user: *mut c_void, ptr: *const u8, len: usize) -> i32 {
    if user.is_null() {
        return -1;
    }
    let Some(message) = text(ptr, len) else {
        return -1;
    };
    let state = &mut *user.cast::<HostState>();
    if state.logs.len() == 256 {
        state.logs.pop_front();
    }
    state.logs.push_back(message);
    0
}
unsafe extern "C" fn register(user: *mut c_void, id: u32, ptr: *const u8, len: usize) -> i32 {
    if user.is_null() || id == 0 {
        return -1;
    }
    let Some(name) = text(ptr, len) else {
        return -1;
    };
    let state = &mut *user.cast::<HostState>();
    if state.registration_closed
        || name.len() > 128
        || state.commands.len() >= 256
        || state.commands.contains_key(&id)
        || state.commands.values().any(|s| s == &name)
    {
        return -1;
    }
    state.commands.insert(id, name);
    0
}

#[repr(C)]
struct Header {
    abi_version: u32,
    struct_size: usize,
}

pub struct Plugin {
    name: String,
    state: *mut c_void,
    invoke: InvokeFn,
    shutdown: ShutdownFn,
    host: Box<HostState>,
    _api: Box<HostApi>,
    _library: platform::Library,
    _thread: PhantomData<Rc<()>>,
}
impl Plugin {
    /// Load a trusted native library.
    ///
    /// # Safety
    /// The library must implement the documented ABI and obey its pointer,
    /// lifetime and synchronous callback contracts. It executes arbitrary code.
    pub unsafe fn load(path: &Path) -> Result<Self, String> {
        let path = path.canonicalize().map_err(|e| e.to_string())?;
        let library = platform::Library::open(&path)?;
        let entry: EntryFn = std::mem::transmute(library.symbol(ENTRY_SYMBOL)?);
        let descriptor = entry();
        if descriptor.is_null() {
            return Err("Null plugin descriptor".into());
        }
        let header = &*descriptor.cast::<Header>();
        if header.abi_version != ABI_VERSION
            || header.struct_size < std::mem::size_of::<PluginDescriptor>()
        {
            return Err("Unsupported plugin ABI".into());
        }
        let descriptor = &*descriptor;
        let name_len = descriptor
            .name
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(descriptor.name.len());
        let name = std::str::from_utf8(&descriptor.name[..name_len])
            .map_err(|e| e.to_string())?
            .to_owned();
        if name.is_empty() {
            return Err("Plugin name is empty".into());
        }
        let init: InitFn = descriptor.init.ok_or("Missing plugin init")?;
        let invoke = descriptor.invoke.ok_or("Missing plugin invoke")?;
        let shutdown = descriptor.shutdown.ok_or("Missing plugin shutdown")?;
        let mut host = Box::<HostState>::default();
        let api = Box::new(HostApi {
            abi_version: ABI_VERSION,
            struct_size: std::mem::size_of::<HostApi>(),
            user: (&mut *host as *mut HostState).cast(),
            log: Some(log),
            register_command: Some(register),
        });
        let mut state = std::ptr::null_mut();
        if init(&*api, &mut state) != 0 {
            if !state.is_null() {
                shutdown(state);
            }
            return Err("Plugin initialization failed".into());
        }
        host.registration_closed = true;
        Ok(Self {
            name,
            state,
            invoke,
            shutdown,
            host,
            _api: api,
            _library: library,
            _thread: PhantomData,
        })
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn commands(&self) -> impl Iterator<Item = (u32, &str)> {
        self.host
            .commands
            .iter()
            .map(|(&id, name)| (id, name.as_str()))
    }
    pub fn invoke(&mut self, id: u32, data: &[u8]) -> Result<(), String> {
        if !self.host.commands.contains_key(&id) || data.len() > 1024 * 1024 {
            return Err("Invalid plugin command".into());
        }
        let status = unsafe { (self.invoke)(self.state, id, data.as_ptr(), data.len()) };
        if status == 0 {
            Ok(())
        } else {
            Err(format!("Plugin command failed ({status})"))
        }
    }
    pub fn drain_logs(&mut self) -> impl Iterator<Item = String> + '_ {
        self.host.logs.drain(..)
    }
}
impl Drop for Plugin {
    fn drop(&mut self) {
        unsafe {
            (self.shutdown)(self.state);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_registration_is_limited_to_initialization() {
        let mut host = HostState::default();
        let user = (&mut host as *mut HostState).cast();
        let name = b"Example";
        unsafe {
            assert_eq!(register(user, 1, name.as_ptr(), name.len()), 0);
            assert_eq!(register(user, 1, name.as_ptr(), name.len()), -1);
        }
        host.registration_closed = true;
        let other = b"Other";
        unsafe {
            assert_eq!(register(user, 2, other.as_ptr(), other.len()), -1);
            assert_eq!(log(user, other.as_ptr(), other.len()), 0);
        }
        assert_eq!(host.commands.len(), 1);
        assert_eq!(host.logs.pop_front().as_deref(), Some("Other"));
    }
}
