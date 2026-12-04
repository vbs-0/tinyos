//! Win32 window that presents the guest framebuffer and feeds keystrokes to the guest.
//!
//! Plain user32/gdi32 calls, no crates. The guest framebuffer is host memory shared with
//! the hypervisor, so painting is a single StretchDIBits per frame. A dedicated present
//! thread repaints at ~60 Hz straight into the window DC: a WM_TIMER-driven InvalidateRect
//! tops out at 30 Hz and starves entirely while mouse-move messages flood the queue, which
//! made the pointer feel like 15 fps.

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
    fn BeginPaint(hwnd: Hwnd, paint: *mut [u64; 16]) -> *mut c_void;
    fn EndPaint(hwnd: Hwnd, paint: *const [u64; 16]) -> i32;
    fn GetClientRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
    fn LoadCursorW(instance: *mut c_void, name: usize) -> *mut c_void;
    fn LoadIconW(instance: *mut c_void, name: *const u16) -> *mut c_void;
    fn SetForegroundWindow(hwnd: Hwnd) -> i32;
    fn SetCursor(cursor: *mut c_void) -> *mut c_void;
    fn SetCapture(hwnd: Hwnd) -> Hwnd;
    fn ReleaseCapture() -> i32;
    fn GetDC(hwnd: Hwnd) -> *mut c_void;
    fn ReleaseDC(hwnd: Hwnd, dc: *mut c_void) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn Sleep(ms: u32);
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
}

#[link(name = "winmm")]
extern "system" {
    fn timeBeginPeriod(period: u32) -> u32;
    fn timeEndPeriod(period: u32) -> u32;
}

type DwmSetWindowAttribute = unsafe extern "system" fn(Hwnd, u32, *const c_void, u32) -> i32;

/// Ask DWM for the immersive dark title bar. Windows 10 20H1+ uses attribute 20; earlier
/// Windows 10 builds use 19. Both fail harmlessly on a system without DWM.
unsafe fn dark_title_bar(hwnd: Hwnd) {
    let module = LoadLibraryW(wide("dwmapi.dll").as_ptr());
    if module.is_null() {
        return;
    }
    let function = GetProcAddress(module, b"DwmSetWindowAttribute\0".as_ptr());
    if function.is_null() {
        return;
    }
    let set_attribute: DwmSetWindowAttribute = core::mem::transmute(function);
    let enabled: u32 = 1;
    let value = &enabled as *const u32 as *const c_void;
    let result = set_attribute(hwnd, 20, value, 4);
    eprintln!("emu: dark title bar attribute 20 returned {result}");
    if result != 0 {
        eprintln!("emu: dark title bar attribute 19 returned {}", set_attribute(hwnd, 19, value, 4));
    }
    // Windows 11 also lets the caption match the guest's navy directly.
    let caption: u32 = 0x001b_120d; // COLORREF is 0x00BBGGRR for #0d121b.
    let text: u32 = 0x00ff_ffff;
    eprintln!("emu: caption color returned {}", set_attribute(hwnd, 35, &caption as *const u32 as *const c_void, 4));
    eprintln!("emu: caption text returned {}", set_attribute(hwnd, 36, &text as *const u32 as *const c_void, 4));
}

static HWND_SHARED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Blits the shared framebuffer into the window at its client size. Called from WM_PAINT
/// and from the present thread.
unsafe fn present(hwnd: Hwnd, hdc: *mut c_void) {
    let framebuffer = FB_POINTER.load(Ordering::SeqCst);
    if framebuffer == 0 {
        return;
    }
    let mut client = Rect { left: 0, top: 0, right: 0, bottom: 0 };
    GetClientRect(hwnd, &mut client);
    if client.right <= 0 || client.bottom <= 0 {
        return;
    }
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
    // HALFTONE is expensive and only worth it when the window is actually scaled;
    // at the native 1:1 size the fast mode is identical.
    let scaled = client.right != FB_WIDTH as i32 || client.bottom != FB_HEIGHT as i32;
    SetStretchBltMode(hdc, if scaled { 4 } else { 3 });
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

/// Repaints the window straight into its DC at ~60 Hz, independent of the message queue.
/// Mouse input floods the queue during movement and starves timer/paint messages, so the
/// present path must not depend on either.
fn present_loop() {
    unsafe {
        timeBeginPeriod(1);
        while !QUIT.load(Ordering::SeqCst) {
            let hwnd = HWND_SHARED.load(Ordering::SeqCst) as Hwnd;
            if !hwnd.is_null() {
                let hdc = GetDC(hwnd);
                if !hdc.is_null() {
                    present(hwnd, hdc);
                    ReleaseDC(hwnd, hdc);
                }
            }
            Sleep(15);
        }
        timeEndPeriod(1);
    }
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
            // WM_PAINT (rare - the present thread repaints continuously; this covers
            // Windows-initiated repaints after minimize/uncover)
            let mut paint = [0u64; 16];
            let hdc = BeginPaint(hwnd, &mut paint);
            present(hwnd, hdc);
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
        0x0100 => {
            // WM_KEYDOWN: arrows never produce WM_CHAR, so encode them here in the
            // guest's 0x81-0x84 range (matching virtio-input).
            let byte = match wparam {
                0x26 => Some(0x81u8), // VK_UP
                0x28 => Some(0x82),   // VK_DOWN
                0x25 => Some(0x83),   // VK_LEFT
                0x27 => Some(0x84),   // VK_RIGHT
                _ => None,
            };
            if let Some(byte) = byte {
                INPUT.lock().unwrap().push_back(byte);
            }
            0
        }
        0x0102 => {
            // WM_CHAR: printable characters, plus control bytes 1-26 so that
            // Ctrl+A/C/S/V/X reach the guest (Ctrl+letter arrives as a control byte).
            let character = wparam as u32;
            let byte = match character {
                13 => Some(b'\n'),
                1..=7 | 8 | 9 | 10..=26 | 32..=126 => Some(character as u8),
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
        let instance = GetModuleHandleW(std::ptr::null());
        let icon = LoadIconW(null_mut(), 1usize as *const u16);
        let class = WndClass {
            style: 0,
            proc_: window_proc,
            class_extra: 0,
            window_extra: 0,
            instance,
            icon,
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
            0x00CF_0000, // WS_OVERLAPPEDWINDOW; shown after the dark title bar is set
            100,
            60,
            FB_WIDTH as i32 + 16,
            FB_HEIGHT as i32 + 39,
            null_mut(),
            null_mut(),
            instance,
            null_mut(),
        );
        if hwnd.is_null() {
            eprintln!("emu: could not create a window");
            return;
        }
        HWND_SHARED.store(hwnd as usize, Ordering::SeqCst);
        dark_title_bar(hwnd);
        ShowWindow(hwnd, 5);
        dark_title_bar(hwnd);
        SetForegroundWindow(hwnd);
        std::thread::spawn(|| {
            Sleep(500);
            let hwnd = HWND_SHARED.load(Ordering::SeqCst) as Hwnd;
            if !hwnd.is_null() {
                dark_title_bar(hwnd);
            }
        });
        std::thread::spawn(present_loop);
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
