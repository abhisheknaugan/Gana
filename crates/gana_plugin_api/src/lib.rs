//! Versioned C ABI for trusted Gana plugins. All callbacks are synchronous.
use std::ffi::c_void;

pub const ABI_VERSION: u32 = 1;
pub const ENTRY_SYMBOL: &[u8] = b"gana_plugin_entry\0";

pub type LogFn = unsafe extern "C" fn(*mut c_void, *const u8, usize) -> i32;
pub type RegisterCommandFn = unsafe extern "C" fn(*mut c_void, u32, *const u8, usize) -> i32;

#[repr(C)]
pub struct HostApi {
    pub abi_version: u32,
    pub struct_size: usize,
    pub user: *mut c_void,
    pub log: Option<LogFn>,
    pub register_command: Option<RegisterCommandFn>,
}

pub type InitFn = unsafe extern "C" fn(*const HostApi, *mut *mut c_void) -> i32;
pub type InvokeFn = unsafe extern "C" fn(*mut c_void, u32, *const u8, usize) -> i32;
pub type ShutdownFn = unsafe extern "C" fn(*mut c_void);

#[repr(C)]
pub struct PluginDescriptor {
    pub abi_version: u32,
    pub struct_size: usize,
    pub name: [u8; 64],
    pub init: Option<InitFn>,
    pub invoke: Option<InvokeFn>,
    pub shutdown: Option<ShutdownFn>,
}
pub type EntryFn = unsafe extern "C" fn() -> *const PluginDescriptor;
