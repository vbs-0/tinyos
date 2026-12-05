//! Host-side probe for the WinHTTP websocket path: connects to a target ws url, sends a frame,
//! reads one, prints every step. Iterating here takes seconds instead of a VM boot.

use std::ffi::c_void;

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

#[link(name = "kernel32")]
extern "system" {
    fn GetLastError() -> u32;
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn err(tag: &str) {
    println!("{tag}: last error {}", unsafe { GetLastError() });
}

fn main() {
    let url = std::env::args().nth(1).unwrap_or_else(|| "ws://127.0.0.1:8766/realtime".to_string());
    let secure = url.starts_with("wss://");
    let rest = &url[if secure { 6 } else { 5 }..];
    let (hostport, path) = match rest.find(|c| c == '/' || c == '?' || c == '#') {
        Some(i) => (&rest[..i], rest[i..].to_string()),
        None => (rest, "/".to_string()),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if p.bytes().all(|b| b.is_ascii_digit()) && !h.contains(':') => (h.to_string(), p.parse::<u16>().unwrap()),
        _ => (hostport.to_string(), if secure { 443 } else { 80 }),
    };
    println!("target host={host} port={port} path={path} secure={secure}");
    unsafe {
        let session = WinHttpOpen(wide("tinyos").as_ptr(), 0, std::ptr::null(), std::ptr::null(), 0);
        println!("session: {session:?}");
        if session.is_null() {
            return err("open");
        }
        WinHttpSetTimeouts(session, 10_000, 10_000, 30_000, 0);
        let connect = WinHttpConnect(session, wide(&host).as_ptr(), port, 0);
        println!("connect: {connect:?}");
        if connect.is_null() {
            return err("connect");
        }
        let request = WinHttpOpenRequest(connect, wide("GET").as_ptr(), wide(&path).as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null(), if secure { 0x00800000 } else { 0 });
        println!("request: {request:?}");
        if request.is_null() {
            return err("openrequest");
        }
        let opt = WinHttpSetOption(request, 114, std::ptr::null(), 0);
        println!("upgrade option: {opt}");
        if opt == 0 {
            err("setoption");
        }
        let header = wide("Sec-WebSocket-Protocol: chat\r\n");
        let add = WinHttpAddRequestHeaders(request, header.as_ptr(), u32::MAX, 0x80000000);
        println!("add protocol header: {add}");
        println!("sending...");
        let sent = WinHttpSendRequest(request, std::ptr::null(), 0, std::ptr::null(), 0, 0, 0);
        println!("send: {sent}");
        if sent == 0 {
            err("send");
            return;
        }
        println!("receiving response...");
        let recv = WinHttpReceiveResponse(request, std::ptr::null_mut());
        println!("receive response: {recv}");
        if recv == 0 {
            err("receiveresponse");
            return;
        }
        let mut status: u32 = 0;
        let mut size = 4u32;
        WinHttpQueryHeaders(request, 19 | 0x20000000, std::ptr::null(), &mut status as *mut u32 as *mut c_void, &mut size, std::ptr::null_mut());
        println!("status: {status}");
        if status != 101 {
            return;
        }
        let ws = WinHttpWebSocketCompleteUpgrade(request, 0);
        println!("upgraded: {ws:?}");
        if ws.is_null() {
            return err("upgrade");
        }
        WinHttpCloseHandle(request);
        let payload = b"probe";
        let send_err = WinHttpWebSocketSend(ws, 2, payload.as_ptr() as *const c_void, payload.len() as u32);
        println!("ws send: {send_err}");
        let mut buf = [0u8; 4096];
        let mut read = 0u32;
        let mut kind = 0u32;
        let recv_err = WinHttpWebSocketReceive(ws, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut read, &mut kind);
        println!("ws receive: err={recv_err} read={read} kind={kind} data={:?}", String::from_utf8_lossy(&buf[..read as usize]));
        WinHttpWebSocketShutdown(ws, 1000, std::ptr::null(), 0);
        WinHttpCloseHandle(ws);
        WinHttpCloseHandle(connect);
        WinHttpCloseHandle(session);
    }
}
