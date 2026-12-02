//! Win32 window that presents the guest framebuffer and feeds keystrokes to the guest.
//!
//! Plain user32/gdi32 calls, no crates. The guest framebuffer is host memory shared with
//! the hypervisor, so painting is a single StretchDIBits per frame (30 Hz timer).

use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::OsStrExt;
use std::ptr::null_mut;
use std::sync::atomic::Ordering;

use crate::boot::{FB_HEIGHT, FB_POINTER, FB_WIDTH, INPUT, MOUSE_BUTTONS, MOUSE_WHEEL, MOUSE_X, MOUSE_Y, QUIT};

type Hwnd = *mut c_void;

#[repr(C)]
struct WndClass {
    style: u32,
    proc_: unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize,
    class_extra: i32,
    window_extra: i32,
    instance: *mut c_void,
    icon: *mut c_void,
    cursor: *mut c_void,
    background: *mut c_void,
    menu: *const u16,
    class_name: *const u16,
}

#[repr(C)]
struct Msg {
    hwnd: Hwnd,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    x: i32,
    y: i32,
}

#[repr(C)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct BitmapInfoHeader {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bit_count: u16,
    compression: u32,
    size_image: u32,
    x_pels: i32,
    y_pels: i32,
    colors_used: u32,
    colors_important: u32,
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassW(class: *const WndClass) -> u16;
    fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: Hwnd, menu: *mut c_void, instance: *mut c_void, param: *mut c_void) -> Hwnd;
    fn ShowWindow(hwnd: Hwnd, command: i32) -> i32;
    fn GetMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn DefWindowProcW(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> isize;
    fn PostQuitMessage(code: i32);
    fn SetTimer(hwnd: Hwnd, id: usize, elapsed: u32, callback: *mut c_void) -> usize;
    fn InvalidateRect(hwnd: Hwnd, rect: *const Rect, erase: i32) -> i32;
    fn BeginPaint(hwnd: Hwnd, paint: *mut [u64; 16]) -> *mut c_void;
    fn EndPaint(hwnd: Hwnd, paint: *const [u64; 16]) -> i32;
    fn GetClientRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
    fn LoadCursorW(instance: *mut c_void, name: usize) -> *mut c_void;
    fn SetForegroundWindow(hwnd: Hwnd) -> i32;
    fn SetCursor(cursor: *mut c_void) -> *mut c_void;
    fn SetCapture(hwnd: Hwnd) -> Hwnd;
    fn ReleaseCapture() -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn StretchDIBits(hdc: *mut c_void, xd: i32, yd: i32, wd: i32, hd: i32, xs: i32, ys: i32, ws: i32, hs: i32, bits: *const c_void, info: *const BitmapInfoHeader, usage: u32, rop: u32) -> i32;
    fn SetStretchBltMode(hdc: *mut c_void, mode: i32) -> i32;
}

fn wide(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn window_proc(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> isize {
    match message {
        0x000F => {
            // WM_PAINT
            let mut paint = [0u64; 16];
            let hdc = BeginPaint(hwnd, &mut paint);
            let framebuffer = FB_POINTER.load(Ordering::SeqCst);
            if framebuffer != 0 {
                let mut client = Rect { left: 0, top: 0, right: 0, bottom: 0 };
                GetClientRect(hwnd, &mut client);
                let info = BitmapInfoHeader {
                    size: 40,
                    width: FB_WIDTH as i32,
                    height: -(FB_HEIGHT as i32),
                    planes: 1,
                    bit_count: 32,
                    compression: 0,
                    size_image: 0,
                    x_pels: 0,
                    y_pels: 0,
                    colors_used: 0,
                    colors_important: 0,
                };
                SetStretchBltMode(hdc, 4); // HALFTONE
                StretchDIBits(
                    hdc,
                    0,
                    0,
                    client.right,
                    client.bottom,
                    0,
                    0,
                    FB_WIDTH as i32,
                    FB_HEIGHT as i32,
                    framebuffer as *const c_void,
                    &info,
                    0,
                    0x00CC_0020,
                );
            }
            EndPaint(hwnd, &paint);
            0
        }
        0x0200 | 0x0201 | 0x0202 | 0x0204 | 0x0205 => {
            // WM_MOUSEMOVE, WM_LBUTTONDOWN/UP, WM_RBUTTONDOWN/UP
            let mut client = Rect { left: 0, top: 0, right: 1, bottom: 1 };
            GetClientRect(hwnd, &mut client);
            let x = (lparam & 0xFFFF) as i16 as i64;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i64;
            let fx = (x * FB_WIDTH as i64 / client.right.max(1) as i64).clamp(0, FB_WIDTH as i64 - 1);
            let fy = (y * FB_HEIGHT as i64 / client.bottom.max(1) as i64).clamp(0, FB_HEIGHT as i64 - 1);
            MOUSE_X.store(fx as u32, Ordering::SeqCst);
            MOUSE_Y.store(fy as u32, Ordering::SeqCst);
            match message {
                0x0201 => { MOUSE_BUTTONS.fetch_or(1, Ordering::SeqCst); SetCapture(hwnd); }
                0x0202 => { MOUSE_BUTTONS.fetch_and(!1, Ordering::SeqCst); ReleaseCapture(); }
                0x0204 => { MOUSE_BUTTONS.fetch_or(2, Ordering::SeqCst); }
                0x0205 => { MOUSE_BUTTONS.fetch_and(!2, Ordering::SeqCst); }
                _ => {}
            }
            0
        }
        0x020A => {
            // WM_MOUSEWHEEL: high word of wparam is the delta (120 per notch)
            let delta = ((wparam >> 16) & 0xFFFF) as i16 as i32 / 120;
            MOUSE_WHEEL.fetch_add(delta, Ordering::SeqCst);
            0
        }
        0x0020 => {
            // WM_SETCURSOR: the guest draws its own pointer inside the client area
            if (lparam & 0xFFFF) == 1 {
                SetCursor(null_mut());
                1
            } else {
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
        }
        0x0113 => {
            // WM_TIMER
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        0x0102 => {
            // WM_CHAR
            let character = wparam as u32;
            let byte = match character {
                13 => Some(b'\n'),
                8 | 9 | 32..=126 => Some(character as u8),
                _ => None,
            };
            if let Some(byte) = byte {
                INPUT.lock().unwrap().push_back(byte);
            }
            0
        }
        0x0002 => {
            // WM_DESTROY
            QUIT.store(true, Ordering::SeqCst);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

/// Creates the window and runs its message loop until it is closed.
pub fn run() {
    unsafe {
        let class_name = wide("TinyOSEmulator");
        let title = wide("TinyOS");
        let class = WndClass {
            style: 0,
            proc_: window_proc,
            class_extra: 0,
            window_extra: 0,
            instance: null_mut(),
            icon: null_mut(),
            cursor: LoadCursorW(null_mut(), 32512),
            background: null_mut(),
            menu: std::ptr::null(),
            class_name: class_name.as_ptr(),
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            0x00CF_0000 | 0x1000_0000, // WS_OVERLAPPEDWINDOW | WS_VISIBLE
            100,
            60,
            FB_WIDTH as i32 + 16,
            FB_HEIGHT as i32 + 39,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        );
        if hwnd.is_null() {
            eprintln!("emu: could not create a window");
            return;
        }
        ShowWindow(hwnd, 5);
        SetForegroundWindow(hwnd);
        SetTimer(hwnd, 1, 33, null_mut());
        let mut message = Msg { hwnd: null_mut(), message: 0, wparam: 0, lparam: 0, time: 0, x: 0, y: 0 };
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
            if QUIT.load(Ordering::SeqCst) {
                break;
            }
        }
    }
}
