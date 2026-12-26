use super::*;
use std::sync::OnceLock;

pub(super) struct Panel {
    hwnd: Handle,
    dc: Handle,
    rc: Handle,
    font: u32,
    shown: bool,
}

pub(super) unsafe fn close(win: &mut Window) {
    if let Some(panel) = win.native_panel.take() {
        wglMakeCurrent(panel.dc, panel.rc);
        glDeleteLists(panel.font, 96);
        wglMakeCurrent(win.dc, win.rc);
        wglDeleteContext(panel.rc);
        ReleaseDC(panel.hwnd, panel.dc);
        DestroyWindow(panel.hwnd);
    }
}

unsafe fn create(win: &Window) -> Result<Panel, String> {
    static REGISTERED: OnceLock<bool> = OnceLock::new();
    let instance = GetModuleHandleW(ptr::null());
    let name = wide("GanaInspectorWindow");
    let registered = REGISTERED.get_or_init(|| {
        let class = WndClass {
            style: 0x23,
            proc: Some(panel_proc),
            cls_extra: 0,
            wnd_extra: 0,
            instance,
            icon: 0,
            cursor: LoadCursorW(0, 32512usize as *const u16),
            background: 0,
            menu_name: ptr::null(),
            class_name: name.as_ptr(),
        };
        RegisterClassW(&class) != 0
    });
    if !registered {
        return Err("Could not register Inspector window".into());
    }
    let (x, y, width, height) = win
        .editor
        .dock
        .native_bounds
        .filter(|&(x, y, w, h)| bounds_on_desktop(x, y, w, h))
        .unwrap_or((
            i32::MIN,
            i32::MIN,
            (win.editor.dock.width + 32).min(500),
            390,
        ));
    let hwnd = CreateWindowExW(
        0,
        name.as_ptr(),
        wide("Gana -- Inspector").as_ptr(),
        0x00ce0000,
        x,
        y,
        width,
        height,
        win.main_hwnd,
        0,
        instance,
        ptr::null_mut(),
    );
    if hwnd == 0 {
        return Err("Could not create Inspector window".into());
    }
    let result = init_gl(hwnd);
    wglMakeCurrent(win.dc, win.rc);
    match result {
        Ok((dc, rc, font)) => Ok(Panel {
            hwnd,
            dc,
            rc,
            font,
            shown: false,
        }),
        Err(error) => {
            DestroyWindow(hwnd);
            Err(error)
        }
    }
}

fn bounds_on_desktop(x: i32, y: i32, w: i32, h: i32) -> bool {
    unsafe {
        let (left, top) = (GetSystemMetrics(76), GetSystemMetrics(77));
        let (width, height) = (GetSystemMetrics(78), GetSystemMetrics(79));
        x < left + width - 80 && y < top + height - 80 && x + w > left + 80 && y + h > top + 80
    }
}

unsafe fn remember_bounds(hwnd: Handle) {
    let mut r = Rect::default();
    if GetWindowRect(hwnd, &mut r) == 0 {
        return;
    }
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if !(290..=500).contains(&w) || !(370..=2000).contains(&h) {
        return;
    }
    WINDOW.with(|cell| {
        if let Ok(mut slot) = cell.try_borrow_mut() {
            if let Some(win) = slot
                .as_mut()
                .filter(|win| win.native_panel.as_ref().is_some_and(|p| p.hwnd == hwnd))
            {
                win.editor.dock.native_bounds = Some((r.left, r.top, w, h));
            }
        }
    });
}

pub(super) unsafe fn sync(win: &mut Window) {
    if !win.editor.dock.detached {
        close(win);
        return;
    }
    let show = win.editor.play.is_none()
        && win.editor.world_preview.is_none()
        && win.editor.dock.visible
        && win.editor.dock.inspector_visible;
    if show && win.native_panel.is_none() {
        match create(win) {
            Ok(panel) => win.native_panel = Some(panel),
            Err(error) => {
                win.editor.dock.join_inspector();
                win.editor.status = error.clone();
                if win.detached_smoke {
                    win.smoke_error = Some(error);
                    win.painted = true;
                    PostMessageW(win.main_hwnd, 0x8001, 0, 0);
                }
                return;
            }
        }
    }
    if let Some(panel) = &mut win.native_panel {
        if panel.shown != show {
            panel.shown = show;
            ShowWindow(panel.hwnd, if show { 1 } else { 0 });
        }
        if show {
            if win.editor.dock.native_bounds.is_none() {
                let mut r = Rect::default();
                if GetWindowRect(panel.hwnd, &mut r) != 0 {
                    let (w, h) = (r.right - r.left, r.bottom - r.top);
                    if (290..=500).contains(&w) && (370..=2000).contains(&h) {
                        win.editor.dock.native_bounds = Some((r.left, r.top, w, h));
                    }
                }
            }
            invalidate(panel.hwnd);
        }
    }
}

unsafe extern "system" fn panel_proc(hwnd: Handle, msg: u32, wp: usize, lp: isize) -> isize {
    if msg == 0x0024 && lp != 0 {
        let info = &mut *(lp as *mut MinMaxInfo);
        info.min_track = Point { x: 290, y: 370 };
        info.max_track.x = 500;
        return 0;
    }
    if msg == ERASE {
        return 1;
    }
    if msg == CLOSE {
        WINDOW.with(|cell| {
            if let Ok(slot) = cell.try_borrow() {
                if let Some(win) = slot.as_ref() {
                    PostMessageW(win.main_hwnd, PANEL_CLOSE, 0, 0);
                }
            }
        });
        return 0;
    }
    if msg == PAINT {
        let mut paint: Paint = std::mem::zeroed();
        BeginPaint(hwnd, &mut paint);
        WINDOW.with(|cell| {
            if let Ok(mut slot) = cell.try_borrow_mut() {
                if let Some(win) = slot.as_mut() {
                    if let Some(panel) = win.native_panel.as_ref().filter(|p| p.hwnd == hwnd) {
                        let (w,h) = dimensions(hwnd);
                        if w > 0 && h > 0 && wglMakeCurrent(panel.dc, panel.rc) != 0 {
                            render::draw_detached_inspector(&win.editor, w.clamp(260,480), h, panel.font);
                            let error = glGetError();
                            SwapBuffers(panel.dc);
                            wglMakeCurrent(win.dc, win.rc);
                            if win.detached_smoke && !win.painted {
                                win.painted = true;
                                println!("Detached Inspector smoke test -- {w}x{h}, OpenGL error {error}");
                                if error != 0 { win.smoke_error = Some(format!("Detached Inspector OpenGL error {error}")); }
                                PostMessageW(hwnd, DOWN, 0, 180 | (105 << 16));
                                PostMessageW(hwnd, CHAR, 'Z' as usize, 0);
                                PostMessageW(hwnd, KEY, 13, 0);
                                PostMessageW(hwnd, CLOSE, 0, 0);
                            }
                        }
                    }
                }
            }
        });
        EndPaint(hwnd, &paint);
        return 0;
    }
    if msg == KEY || msg == CHAR {
        let main = WINDOW.with(|cell| {
            cell.try_borrow()
                .ok()
                .and_then(|slot| slot.as_ref().map(|win| win.main_hwnd))
        });
        if let Some(main) = main {
            if msg == KEY && wp == 80 && key_down(0x11) {
                SetForegroundWindow(main);
            }
            // Dispatch directly so the message loop does not translate the key twice.
            SendMessageW(main, msg, wp, lp);
        }
        return 0;
    }
    if matches!(msg, MOVE | UP | CAPTURE_CHANGED | WHEEL) {
        WINDOW.with(|cell| {
            if let Ok(mut slot) = cell.try_borrow_mut() {
                if let Some(win) = slot.as_mut() {
                    if msg == MOVE {
                        if let Some(drag) = win.value_drag.as_mut() {
                            let pixels = xy(lp).0 - drag.start_x;
                            if pixels.abs() >= 3 || drag.moved {
                                drag.moved = true;
                                if let Some(edit) =
                                    win.editor.edit.as_mut().filter(|e| e.field == drag.field)
                                {
                                    edit.text = format!(
                                        "{:.3}",
                                        crate::details::drag_value(
                                            drag.value,
                                            pixels,
                                            drag.field,
                                            key_down(0x10)
                                        )
                                    );
                                    edit.replace = false;
                                }
                            }
                        }
                    } else if msg == UP {
                        if let Some(drag) = win.value_drag.take() {
                            if drag.moved {
                                win.editor.commit_edit();
                            }
                            ReleaseCapture();
                        }
                    } else if msg == CAPTURE_CHANGED {
                        if win.value_drag.take().is_some() {
                            win.editor.edit = None;
                        }
                    } else if crate::details::active(&win.editor) {
                        let (_, height) = dimensions(hwnd);
                        let (_, top, bottom) = crate::details::content_bounds(
                            crate::details::detached_geometry(320, height),
                            height,
                        );
                        let visible = ((bottom - top).max(0) / crate::details::ROW_HEIGHT) as usize;
                        let count = crate::details::rows(&win.editor).len();
                        let delta = ((wp >> 16) as u16 as i16) as i32 / 120;
                        win.editor.details.scroll_by(-delta * 3, count, visible);
                    }
                }
            }
        });
        invalidate(hwnd);
        return 0;
    }
    if msg == DOWN {
        let (x, y) = xy(lp);
        let (w, height) = dimensions(hwnd);
        WINDOW.with(|cell| {
            if let Ok(mut slot) = cell.try_borrow_mut() {
                if let Some(win) = slot.as_mut() {
                    if win.editor.play.is_some() || win.editor.world_preview.is_some() {
                        return;
                    }
                    let width = w.clamp(260, 480);
                    if let Some(hit) = crate::details::hit(
                        &win.editor,
                        crate::details::detached_geometry(width, height),
                        height,
                        x,
                        y,
                    ) {
                        if let crate::details::Hit::Row(crate::details::Row::Property(
                            _,
                            _,
                            field,
                        )) = &hit
                        {
                            if crate::details::numeric(*field) {
                                win.editor.commit_edit();
                                win.editor.begin_edit(*field);
                                if let Some(value) = win
                                    .editor
                                    .edit
                                    .as_ref()
                                    .and_then(|e| e.text.parse::<f32>().ok())
                                {
                                    win.value_drag = Some(ValueDrag {
                                        field: *field,
                                        start_x: x,
                                        value,
                                        moved: false,
                                    });
                                    SetCapture(hwnd);
                                }
                                return;
                            }
                        }
                        details_click(win.main_hwnd, &mut win.editor, hit);
                        return;
                    }
                    if (0..width).contains(&x) && (0..330).contains(&y) {
                        let saved = win.editor.dock;
                        win.editor.dock = dock::Dock {
                            bottom_height: 0,
                            inspector_bottom: false,
                            scene_height: 210,
                            side: Side::Right,
                            visible: true,
                            width,
                            scene_visible: false,
                            inspector_visible: true,
                            inspector_side: None,
                            floating: None,
                            detached: false,
                            native_bounds: None,
                        };
                        click(
                            win.main_hwnd,
                            &mut win.editor,
                            320 + x,
                            y + 54 + crate::editor::PANEL_SHIFT,
                            320 + width,
                            780,
                        );
                        let close_requested = !win.editor.dock.inspector_visible;
                        win.editor.dock = saved;
                        if close_requested {
                            PostMessageW(win.main_hwnd, PANEL_CLOSE, 0, 0);
                        } else {
                            PostMessageW(win.main_hwnd, PANEL_SYNC, 0, 0);
                        }
                    }
                }
            }
        });
        invalidate(hwnd);
        return 0;
    }
    if msg == SIZE || msg == 0x0003 {
        remember_bounds(hwnd);
    }
    if msg == SIZE {
        invalidate(hwnd);
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}
