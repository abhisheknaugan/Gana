use gana_plugin_api::{HostApi, PluginDescriptor, ABI_VERSION};
use std::ffi::c_void;

struct State {
    host: *const HostApi,
}
unsafe extern "C" fn init(host: *const HostApi, state: *mut *mut c_void) -> i32 {
    if host.is_null() || state.is_null() {
        return -1;
    }
    let api = &*host;
    if api.abi_version != ABI_VERSION || api.struct_size < std::mem::size_of::<HostApi>() {
        return -1;
    }
    let Some(register) = api.register_command else {
        return -1;
    };
    let name = b"Example: say hello";
    if register(api.user, 1, name.as_ptr(), name.len()) != 0 {
        return -1;
    }
    *state = Box::into_raw(Box::new(State { host })).cast();
    0
}
unsafe extern "C" fn invoke(
    state: *mut c_void,
    command: u32,
    _data: *const u8,
    _len: usize,
) -> i32 {
    if state.is_null() || command != 1 {
        return -1;
    }
    let host = &*(*state.cast::<State>()).host;
    let Some(log) = host.log else {
        return -1;
    };
    let message = b"Hello from the example plugin";
    log(host.user, message.as_ptr(), message.len())
}
unsafe extern "C" fn shutdown(state: *mut c_void) {
    if !state.is_null() {
        drop(Box::from_raw(state.cast::<State>()));
    }
}
const fn name() -> [u8; 64] {
    let mut result = [0; 64];
    let text = b"Example plugin";
    let mut i = 0;
    while i < text.len() {
        result[i] = text[i];
        i += 1;
    }
    result
}
static DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    abi_version: ABI_VERSION,
    struct_size: std::mem::size_of::<PluginDescriptor>(),
    name: name(),
    init: Some(init),
    invoke: Some(invoke),
    shutdown: Some(shutdown),
};

#[no_mangle]
pub extern "C" fn gana_plugin_entry() -> *const PluginDescriptor {
    &DESCRIPTOR
}
