//! Relative mouse input for the standalone Windows player.
use crate::native::Handle;
use std::ffi::c_void;

#[repr(C)]
struct Device {
    usage_page: u16,
    usage: u16,
    flags: u32,
    target: Handle,
}

#[repr(C)]
#[derive(Default)]
struct Header {
    kind: u32,
    size: u32,
    device: usize,
    parameter: usize,
}

#[repr(C)]
#[derive(Default)]
struct MousePacket {
    header: Header,
    flags: u16,
    padding: u16,
    buttons: u32,
    raw_buttons: u32,
    x: i32,
    y: i32,
    extra: u32,
}

#[link(name = "user32")]
extern "system" {
    fn RegisterRawInputDevices(devices: *const Device, count: u32, size: u32) -> i32;
    fn GetRawInputData(
        input: isize,
        command: u32,
        data: *mut c_void,
        size: *mut u32,
        header_size: u32,
    ) -> u32;
    fn ShowCursor(show: i32) -> i32;
    fn SetCapture(hwnd: Handle) -> Handle;
    fn ReleaseCapture() -> i32;
}

pub struct MouseLook {
    available: bool,
    captured: bool,
}

impl MouseLook {
    pub fn new(hwnd: Handle) -> Self {
        let device = Device {
            usage_page: 1,
            usage: 2,
            flags: 0,
            target: hwnd,
        };
        let available = unsafe {
            RegisterRawInputDevices(&device, 1, std::mem::size_of::<Device>() as u32) != 0
        };
        Self {
            available,
            captured: false,
        }
    }

    pub fn captured(&self) -> bool {
        self.captured
    }
    pub fn capture(&mut self, hwnd: Handle) -> bool {
        if !self.available || self.captured {
            return self.captured;
        }
        unsafe {
            SetCapture(hwnd);
            ShowCursor(0);
        }
        self.captured = true;
        true
    }

    pub fn release(&mut self) {
        if self.captured {
            self.captured = false;
            unsafe {
                ShowCursor(1);
                ReleaseCapture();
            }
        }
    }

    pub fn delta(&self, input: isize) -> Option<[f32; 2]> {
        if !self.captured {
            return None;
        }
        let mut packet = MousePacket::default();
        let mut size = std::mem::size_of::<MousePacket>() as u32;
        let result = unsafe {
            GetRawInputData(
                input,
                0x10000003,
                (&mut packet as *mut MousePacket).cast(),
                &mut size,
                std::mem::size_of::<Header>() as u32,
            )
        };
        if result == u32::MAX
            || result < std::mem::size_of::<MousePacket>() as u32
            || packet.header.kind != 0
            || packet.flags & 1 != 0
        {
            return None;
        }
        Some([packet.x as f32, packet.y as f32])
    }
}

impl Drop for MouseLook {
    fn drop(&mut self) {
        self.release();
    }
}
