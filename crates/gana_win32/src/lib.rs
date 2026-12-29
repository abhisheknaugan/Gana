#![cfg(windows)]
#![allow(non_snake_case, dead_code)]
use std::ffi::c_void;

pub type Handle = isize;
pub type WndProc = unsafe extern "system" fn(Handle, u32, usize, isize) -> isize;

#[link(name = "dwmapi")]
extern "system" {
    pub fn DwmSetWindowAttribute(
        hwnd: Handle,
        attribute: u32,
        value: *const c_void,
        size: u32,
    ) -> i32;
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}
#[repr(C)]
pub struct TrackMouse {
    pub size: u32,
    pub flags: u32,
    pub hwnd: Handle,
    pub hover_time: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}
#[repr(C)]
pub struct MinMaxInfo {
    pub reserved: Point,
    pub max_size: Point,
    pub max_position: Point,
    pub min_track: Point,
    pub max_track: Point,
}
#[repr(C)]
pub struct WndClass {
    pub style: u32,
    pub proc: Option<WndProc>,
    pub cls_extra: i32,
    pub wnd_extra: i32,
    pub instance: Handle,
    pub icon: Handle,
    pub cursor: Handle,
    pub background: Handle,
    pub menu_name: *const u16,
    pub class_name: *const u16,
}
#[repr(C)]
#[derive(Default)]
pub struct Msg {
    pub hwnd: Handle,
    pub message: u32,
    pub wparam: usize,
    pub lparam: isize,
    pub time: u32,
    pub pt: Point,
    pub private: u32,
}
#[repr(C)]
pub struct Paint {
    pub dc: Handle,
    pub erase: i32,
    pub rect: Rect,
    pub restore: i32,
    pub inc_update: i32,
    pub reserved: [u8; 32],
}
#[repr(C)]
pub struct PixelFormat {
    pub size: u16,
    pub version: u16,
    pub flags: u32,
    pub pixel_type: u8,
    pub color_bits: u8,
    pub red_bits: u8,
    pub red_shift: u8,
    pub green_bits: u8,
    pub green_shift: u8,
    pub blue_bits: u8,
    pub blue_shift: u8,
    pub alpha_bits: u8,
    pub alpha_shift: u8,
    pub accum_bits: u8,
    pub accum_red: u8,
    pub accum_green: u8,
    pub accum_blue: u8,
    pub accum_alpha: u8,
    pub depth_bits: u8,
    pub stencil_bits: u8,
    pub aux_buffers: u8,
    pub layer_type: u8,
    pub reserved: u8,
    pub layer_mask: u32,
    pub visible_mask: u32,
    pub damage_mask: u32,
}
#[repr(C)]
pub struct OpenFileName {
    pub size: u32,
    pub owner: Handle,
    pub instance: Handle,
    pub filter: *const u16,
    pub custom_filter: *mut u16,
    pub max_custom_filter: u32,
    pub filter_index: u32,
    pub file: *mut u16,
    pub max_file: u32,
    pub file_title: *mut u16,
    pub max_file_title: u32,
    pub initial_dir: *const u16,
    pub title: *const u16,
    pub flags: u32,
    pub file_offset: u16,
    pub file_extension: u16,
    pub default_ext: *const u16,
    pub custom_data: isize,
    pub hook: usize,
    pub template_name: *const u16,
    pub reserved: *mut c_void,
    pub reserved_flags: u32,
    pub flags_ex: u32,
}

#[link(name = "user32")]
extern "system" {
    pub fn SetProcessDpiAwarenessContext(context: isize) -> i32;
    pub fn RegisterClassW(class: *const WndClass) -> u16;
    pub fn CreateWindowExW(
        ex: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: Handle,
        menu: Handle,
        instance: Handle,
        param: *mut c_void,
    ) -> Handle;
    pub fn DefWindowProcW(hwnd: Handle, msg: u32, wp: usize, lp: isize) -> isize;
    pub fn DestroyWindow(hwnd: Handle) -> i32;
    pub fn ShowWindow(hwnd: Handle, command: i32) -> i32;
    pub fn UpdateWindow(hwnd: Handle) -> i32;
    pub fn PeekMessageW(msg: *mut Msg, hwnd: Handle, min: u32, max: u32, remove: u32) -> i32;
    pub fn GetForegroundWindow() -> Handle;
    pub fn GetMessageW(msg: *mut Msg, hwnd: Handle, min: u32, max: u32) -> i32;
    pub fn TranslateMessage(msg: *const Msg) -> i32;
    pub fn DispatchMessageW(msg: *const Msg) -> isize;
    pub fn PostQuitMessage(code: i32);
    pub fn LoadCursorW(instance: Handle, name: *const u16) -> Handle;
    pub fn SetCursor(cursor: Handle) -> Handle;
    pub fn GetDC(hwnd: Handle) -> Handle;
    pub fn ReleaseDC(hwnd: Handle, dc: Handle) -> i32;
    pub fn BeginPaint(hwnd: Handle, paint: *mut Paint) -> Handle;
    pub fn EndPaint(hwnd: Handle, paint: *const Paint) -> i32;
    pub fn GetClientRect(hwnd: Handle, rect: *mut Rect) -> i32;
    pub fn GetWindowRect(hwnd: Handle, rect: *mut Rect) -> i32;
    pub fn IsZoomed(hwnd: Handle) -> i32;
    pub fn SetWindowPos(
        hwnd: Handle,
        after: Handle,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> i32;
    pub fn GetSystemMetrics(index: i32) -> i32;
    pub fn InvalidateRect(hwnd: Handle, rect: *const Rect, erase: i32) -> i32;
    pub fn SetCapture(hwnd: Handle) -> Handle;
    pub fn ReleaseCapture() -> i32;
    pub fn SetTimer(hwnd: Handle, id: usize, interval: u32, callback: usize) -> usize;
    pub fn KillTimer(hwnd: Handle, id: usize) -> i32;
    pub fn GetKeyState(key: i32) -> i16;
    pub fn GetAsyncKeyState(key: i32) -> i16;
    pub fn GetCursorPos(point: *mut Point) -> i32;
    pub fn TrackMouseEvent(event: *mut TrackMouse) -> i32;
    pub fn ScreenToClient(hwnd: Handle, point: *mut Point) -> i32;
    pub fn MessageBoxW(hwnd: Handle, text: *const u16, caption: *const u16, kind: u32) -> i32;
    pub fn SetWindowTextW(hwnd: Handle, text: *const u16) -> i32;
    pub fn SetForegroundWindow(hwnd: Handle) -> i32;
    pub fn PostMessageW(hwnd: Handle, msg: u32, wp: usize, lp: isize) -> i32;
    pub fn SendMessageW(hwnd: Handle, msg: u32, wp: usize, lp: isize) -> isize;
}
#[link(name = "kernel32")]
extern "system" {
    pub fn GetModuleHandleW(name: *const u16) -> Handle;
    pub fn AttachConsole(process_id: u32) -> i32;
}
#[link(name = "gdi32")]
extern "system" {
    pub fn ChoosePixelFormat(dc: Handle, pfd: *const PixelFormat) -> i32;
    pub fn SetPixelFormat(dc: Handle, format: i32, pfd: *const PixelFormat) -> i32;
    pub fn SwapBuffers(dc: Handle) -> i32;
    pub fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strike: u32,
        charset: u32,
        out_precision: u32,
        clip_precision: u32,
        quality: u32,
        pitch: u32,
        face: *const u16,
    ) -> Handle;
    pub fn SelectObject(dc: Handle, obj: Handle) -> Handle;
    pub fn DeleteObject(obj: Handle) -> i32;
}
#[link(name = "comdlg32")]
extern "system" {
    pub fn GetOpenFileNameW(data: *mut OpenFileName) -> i32;
    pub fn GetSaveFileNameW(data: *mut OpenFileName) -> i32;
}
#[repr(C)]
pub struct BrowseInfo {
    pub owner: Handle,
    pub root: *const c_void,
    pub display_name: *mut u16,
    pub title: *const u16,
    pub flags: u32,
    pub callback: *const c_void,
    pub param: isize,
    pub image: i32,
}
#[link(name = "shell32")]
extern "system" {
    pub fn SHBrowseForFolderW(info: *mut BrowseInfo) -> *mut c_void;
    pub fn SHGetPathFromIDListEx(id: *const c_void, path: *mut u16, size: u32, flags: u32) -> i32;
}
#[link(name = "ole32")]
extern "system" {
    pub fn CoInitializeEx(reserved: *mut c_void, mode: u32) -> i32;
    pub fn CoUninitialize();
    pub fn CoTaskMemFree(memory: *mut c_void);
}
#[link(name = "opengl32")]
extern "system" {
    pub fn wglCreateContext(dc: Handle) -> Handle;
    pub fn wglGetProcAddress(name: *const u8) -> *const c_void;
    pub fn wglMakeCurrent(dc: Handle, rc: Handle) -> i32;
    pub fn wglDeleteContext(rc: Handle) -> i32;
    pub fn wglUseFontBitmapsW(dc: Handle, first: u32, count: u32, base: u32) -> i32;
    pub fn glClearColor(r: f32, g: f32, b: f32, a: f32);
    pub fn glClear(mask: u32);
    pub fn glViewport(x: i32, y: i32, w: i32, h: i32);
    pub fn glScissor(x: i32, y: i32, w: i32, h: i32);
    pub fn glEnable(cap: u32);
    pub fn glDisable(cap: u32);
    pub fn glIsEnabled(cap: u32) -> u8;
    pub fn glGetBooleanv(name: u32, value: *mut u8);
    pub fn glColorMask(r: u8, g: u8, b: u8, a: u8);
    pub fn glFrontFace(mode: u32);
    pub fn glMatrixMode(mode: u32);
    pub fn glLoadIdentity();
    pub fn glMultMatrixf(matrix: *const f32);
    pub fn glFrustum(l: f64, r: f64, b: f64, t: f64, n: f64, f: f64);
    pub fn glOrtho(l: f64, r: f64, b: f64, t: f64, n: f64, f: f64);
    pub fn glPushMatrix();
    pub fn glPopMatrix();
    pub fn glTranslatef(x: f32, y: f32, z: f32);
    pub fn glRotatef(angle: f32, x: f32, y: f32, z: f32);
    pub fn glScalef(x: f32, y: f32, z: f32);
    pub fn glBegin(mode: u32);
    pub fn glEnd();
    pub fn glVertex3f(x: f32, y: f32, z: f32);
    pub fn glVertexPointer(size: i32, kind: u32, stride: i32, pointer: *const c_void);
    pub fn glNormalPointer(kind: u32, stride: i32, pointer: *const c_void);
    pub fn glTexCoordPointer(size: i32, kind: u32, stride: i32, pointer: *const c_void);
    pub fn glEnableClientState(array: u32);
    pub fn glDisableClientState(array: u32);
    pub fn glDrawArrays(mode: u32, first: i32, count: i32);
    pub fn glDrawElements(mode: u32, count: i32, kind: u32, indices: *const c_void);
    pub fn glColor3f(r: f32, g: f32, b: f32);
    pub fn glColor4f(r: f32, g: f32, b: f32, a: f32);
    pub fn glTexCoord2f(s: f32, t: f32);
    pub fn glNormal3f(x: f32, y: f32, z: f32);
    pub fn glGenTextures(n: i32, textures: *mut u32);
    pub fn glDeleteTextures(n: i32, textures: *const u32);
    pub fn glBindTexture(target: u32, texture: u32);
    pub fn glTexParameteri(target: u32, name: u32, value: i32);
    pub fn glTexImage2D(
        target: u32,
        level: i32,
        internal: i32,
        width: i32,
        height: i32,
        border: i32,
        format: u32,
        kind: u32,
        pixels: *const c_void,
    );
    pub fn glTexSubImage2D(
        target: u32,
        level: i32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        format: u32,
        kind: u32,
        pixels: *const c_void,
    );
    pub fn glGetTexImage(target: u32, level: i32, format: u32, kind: u32, pixels: *mut c_void);
    pub fn glCopyTexSubImage2D(
        target: u32,
        level: i32,
        xoffset: i32,
        yoffset: i32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    );
    pub fn glLineWidth(width: f32);
    pub fn glPolygonOffset(factor: f32, units: f32);
    pub fn glBlendFunc(source: u32, destination: u32);
    pub fn glDepthMask(enabled: u8);
    pub fn glDrawBuffer(buffer: u32);
    pub fn glReadBuffer(buffer: u32);
    pub fn glRasterPos2f(x: f32, y: f32);
    pub fn glGenLists(range: i32) -> u32;
    pub fn glDeleteLists(list: u32, range: i32);
    pub fn glListBase(base: u32);
    pub fn glCallLists(n: i32, kind: u32, lists: *const c_void);
    pub fn glGetError() -> u32;
    pub fn glGetIntegerv(name: u32, value: *mut i32);
    pub fn glFinish();
    pub fn glReadPixels(
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        format: u32,
        kind: u32,
        data: *mut c_void,
    );
    pub fn glGetString(name: u32) -> *const u8;
}
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub mod audio_output;
pub mod mouse_look;

pub mod ui_text;
