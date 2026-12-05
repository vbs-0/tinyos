//! Host-side WebSocket offload through WinHTTP's native WebSocket API. TLS, framing, ping/pong
//! and masking are all WinHTTP's problem; the emulator just shovels complete messages in both
//! directions. One worker thread per connection owns connect+upgrade+receive; sends are
//! serialized through a mutex on the shared handle.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

#[link(name = "winhttp")]
extern "system" {
    fn WinHttpOpen(agent: *const u16, access: u32, proxy: *const u16, bypass: *const u16, flags: u32) -> *mut c_void;
    fn WinHttpSetTimeouts(handle: *mut c_void, resolve: i32, connect: i32, send: i32, receive: i32) -> i32;
    fn WinHttpConnect(session: *mut c_void, server: *const u16, port: u16, reserved: u32) -> *mut c_void;
    fn WinHttpOpenRequest(connect: *mut c_void, verb: *const u16, object: *const u16, version: *const u16, referrer: *const u16, types: *const *const u16, flags: u32) -> *mut c_void;
    fn WinHttpSetOption(handle: *mut c_void, option: u32, buffer: *const c_void, length: u32) -> i32;
    fn WinHttpAddRequestHeaders(request: *mut c_void, headers: *const u16, length: u32, modifiers: u32) -> i32;
    fn WinHttpSendRequest(request: *mut c_void, headers: *const u16, headers_len: u32, optional: *const c_void, optional_len: u32, total: u32, context: usize) -> i32;
    fn WinHttpReceiveResponse(request: *mut c_void, reserved: *mut c_void) -> i32;
    fn WinHttpQueryHeaders(request: *mut c_void, level: u32, name: *const u16, buffer: *mut c_void, length: *mut u32, index: *mut u32) -> i32;
    fn WinHttpCloseHandle(handle: *mut c_void) -> i32;
    fn WinHttpWebSocketCompleteUpgrade(request: *mut c_void, context: usize) -> *mut c_void;
    fn WinHttpWebSocketSend(ws: *mut c_void, kind: u32, buffer: *const c_void, length: u32) -> u32;
    fn WinHttpWebSocketReceive(ws: *mut c_void, buffer: *mut c_void, capacity: u32, read: *mut u32, kind: *mut u32) -> u32;
    fn WinHttpWebSocketShutdown(ws: *mut c_void, status: u16, reason: *const c_void, length: u32) -> u32;
}

const FLAG_SECURE: u32 = 0x00800000;
const OPTION_UPGRADE_TO_WEB_SOCKET: u32 = 114;
const QUERY_STATUS_CODE: u32 = 19;
const QUERY_FLAG_NUMBER: u32 = 0x20000000;
const ADD_REQ: u32 = 0x20000000;

const BINARY_MESSAGE: u32 = 0;
const BINARY_FRAGMENT: u32 = 1;
const UTF8_MESSAGE: u32 = 2;
const UTF8_FRAGMENT: u32 = 3;
const CLOSE_MESSAGE: u32 = 4;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

struct Handle(*mut c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}
unsafe impl Send for Handle {}

fn session() -> *mut c_void {
    use std::sync::Once;
    static START: Once = Once::new();
    static mut SESSION: *mut c_void = std::ptr::null_mut();
    START.call_once(|| unsafe {
        SESSION = WinHttpOpen(wide("tinyos").as_ptr(), 0, std::ptr::null(), std::ptr::null(), 0);
        // Websockets are long-lived: an idle connection must not die just because the peer is
        // quiet, so the receive timeout is infinite (0) here.
        WinHttpSetTimeouts(SESSION, 10_000, 10_000, 30_000, 0);
    });
    unsafe { SESSION }
}

pub const WS_CONNECTING: u32 = 0;
pub const WS_OPEN: u32 = 1;
pub const WS_CLOSED: u32 = 2;
pub const WS_FAILED: u32 = 3;

pub struct Ws {
    /// Complete incoming messages, oldest first: (is_text, payload).
    pub queue: Mutex<VecDeque<(bool, Vec<u8>)>>,
    pub state: AtomicU32,
    /// Negotiated subprotocol, filled in at upgrade time.
    pub protocol: Mutex<String>,
    cancel: AtomicBool,
    /// The live websocket handle while connected; sends lock this so frames never interleave.
    live: Mutex<usize>,
}

/// Starts a websocket connection from the guest's blob: `url NUL protocols` (protocols may be
/// empty, or comma-separated tokens). Returns immediately; the worker connects in the background.
pub fn start(blob: &[u8]) -> Option<Arc<Ws>> {
    let mut parts = blob.splitn(2, |b| *b == 0);
    let url = String::from_utf8_lossy(parts.next()?).into_owned();
    let protocols = String::from_utf8_lossy(parts.next().unwrap_or(&[])).into_owned();
    if !url.starts_with("wss://") && !url.starts_with("ws://") {
        return None;
    }
    let ws = Arc::new(Ws {
        queue: Mutex::new(VecDeque::new()),
        state: AtomicU32::new(WS_CONNECTING),
        protocol: Mutex::new(String::new()),
        cancel: AtomicBool::new(false),
        live: Mutex::new(0),
    });
    let worker = ws.clone();
    std::thread::spawn(move || run(&worker, &url, &protocols));
    Some(ws)
}

fn run(ws: &Ws, url: &str, protocols: &str) {
    eprintln!("ws: worker start url={url}");
    let fail = |ws: &Ws| {
        if ws.cancel.load(Ordering::SeqCst) {
            ws.state.store(WS_CLOSED, Ordering::SeqCst);
        } else {
            ws.state.store(WS_FAILED, Ordering::SeqCst);
        }
    };
    let secure = url.starts_with("wss://");
    let rest = &url[if secure { 6 } else { 5 }..];
    let (hostport, path) = match rest.find(|c| c == '/' || c == '?' || c == '#') {
        Some(i) => (&rest[..i], {
            let tail = &rest[i..];
            if tail.starts_with('?') || tail.starts_with('#') {
                format!("/{tail}")
            } else {
                tail.to_string()
            }
        }),
        None => (rest, "/".to_string()),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if p.bytes().all(|b| b.is_ascii_digit()) && !h.contains(':') => {
            (h, p.parse::<u16>().unwrap_or(if secure { 443 } else { 80 }))
        }
        _ => (hostport, if secure { 443 } else { 80 }),
    };
    unsafe {
        let session = session();
        if session.is_null() {
            eprintln!("ws: session null");
            return fail(ws);
        }
        let connect = Handle(WinHttpConnect(session, wide(host).as_ptr(), port, 0));
        if connect.0.is_null() {
            eprintln!("ws: connect failed");
            return fail(ws);
        }
        let request = Handle(WinHttpOpenRequest(
            connect.0,
            wide("GET").as_ptr(),
            wide(&path).as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            if secure { FLAG_SECURE } else { 0 },
        ));
        if request.0.is_null() {
            eprintln!("ws: request null");
            return fail(ws);
        }
        if WinHttpSetOption(request.0, OPTION_UPGRADE_TO_WEB_SOCKET, std::ptr::null(), 0) == 0 {
            eprintln!("ws: upgrade option rejected");
            return fail(ws);
        }
        if !protocols.is_empty() {
            let header = format!("Sec-WebSocket-Protocol: {protocols}\r\n");
            if WinHttpAddRequestHeaders(request.0, wide(&header).as_ptr(), u32::MAX, ADD_REQ) == 0 {
                eprintln!("ws: protocol header rejected");
            }
        }
        if WinHttpSendRequest(request.0, std::ptr::null(), 0, std::ptr::null(), 0, 0, 0) == 0 {
            eprintln!("ws: send failed");
            return fail(ws);
        }
        if WinHttpReceiveResponse(request.0, std::ptr::null_mut()) == 0 {
            eprintln!("ws: receive response failed");
            return fail(ws);
        }
        let mut status: u32 = 0;
        let mut size = 4u32;
        if WinHttpQueryHeaders(
            request.0,
            QUERY_STATUS_CODE | QUERY_FLAG_NUMBER,
            std::ptr::null(),
            &mut status as *mut u32 as *mut c_void,
            &mut size,
            std::ptr::null_mut(),
        ) == 0
        {
            return fail(ws);
        }
        if status != 101 {
            eprintln!("ws: handshake status {status}");
            return fail(ws);
        }
        // The negotiated subprotocol, if any, rides back in a response header.
        let name = wide("Sec-WebSocket-Protocol");
        let mut len = 0u32;
        WinHttpQueryHeaders(request.0, 31, name.as_ptr(), std::ptr::null_mut(), &mut len, std::ptr::null_mut());
        if len > 2 {
            let mut raw = vec![0u16; (len as usize + 1) / 2];
            if WinHttpQueryHeaders(request.0, 31, name.as_ptr(), raw.as_mut_ptr() as *mut c_void, &mut len, std::ptr::null_mut()) != 0 {
                let used = (len as usize) / 2;
                *ws.protocol.lock().unwrap() = String::from_utf16_lossy(&raw[..used]).trim().to_string();
            }
        }
        let upgraded = WinHttpWebSocketCompleteUpgrade(request.0, 0);
        if upgraded.is_null() {
            eprintln!("ws: complete upgrade failed");
            return fail(ws);
        }
        eprintln!("ws: upgraded, connection open");
        *ws.live.lock().unwrap() = upgraded as usize;
        ws.state.store(WS_OPEN, Ordering::SeqCst);
        receive_loop(ws, upgraded);
        *ws.live.lock().unwrap() = 0;
        WinHttpCloseHandle(upgraded);
    }
}

fn receive_loop(ws: &Ws, handle: *mut c_void) {
    let mut buffer = vec![0u8; 64 * 1024];
    let mut message: Vec<u8> = Vec::new();
    let mut binary = false;
    let mut fragmented = false;
    loop {
        if ws.cancel.load(Ordering::SeqCst) {
            ws.state.store(WS_CLOSED, Ordering::SeqCst);
            return;
        }
        let mut read = 0u32;
        let mut kind = 0u32;
        let err = unsafe { WinHttpWebSocketReceive(handle, buffer.as_mut_ptr() as *mut c_void, buffer.len() as u32, &mut read, &mut kind) };
        if err != 0 {
            // A cancelled handle surfaces as a generic error here; either way the connection is
            // over, and the state reflects who ended it.
            ws.state.store(if ws.cancel.load(Ordering::SeqCst) { WS_CLOSED } else { WS_FAILED }, Ordering::SeqCst);
            return;
        }
        match kind {
            CLOSE_MESSAGE => {
                ws.state.store(WS_CLOSED, Ordering::SeqCst);
                return;
            }
            UTF8_MESSAGE | BINARY_MESSAGE => {
                let whole = if fragmented {
                    message.extend_from_slice(&buffer[..read as usize]);
                    std::mem::take(&mut message)
                } else {
                    buffer[..read as usize].to_vec()
                };
                let text = kind == UTF8_MESSAGE || (fragmented && !binary);
                ws.queue.lock().unwrap().push_back((text, whole));
                fragmented = false;
            }
            UTF8_FRAGMENT | BINARY_FRAGMENT => {
                if !fragmented {
                    binary = kind == BINARY_FRAGMENT;
                    fragmented = true;
                }
                message.extend_from_slice(&buffer[..read as usize]);
            }
            _ => {}
        }
    }
}

impl Ws {
    /// Queues a frame. Text frames carry UTF-8, binaries raw bytes.
    pub fn send(&self, payload: &[u8], text: bool) -> i64 {
        if self.state.load(Ordering::SeqCst) != WS_OPEN {
            return -9;
        }
        let guard = self.live.lock().unwrap();
        if *guard == 0 {
            return -9;
        }
        let kind = if text { UTF8_MESSAGE } else { BINARY_MESSAGE };
        let err = unsafe { WinHttpWebSocketSend(*guard as *mut c_void, kind, payload.as_ptr() as *const c_void, payload.len() as u32) };
        if err == 0 {
            0
        } else {
            -5
        }
    }

    /// Close handshake, then the receive thread finishes the handle.
    pub fn close(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        if self.state.load(Ordering::SeqCst) == WS_OPEN {
            if let Ok(guard) = self.live.try_lock() {
                if *guard != 0 {
                    unsafe { WinHttpWebSocketShutdown(*guard as *mut c_void, 1000, std::ptr::null(), 0) };
                }
            }
        }
    }
}
