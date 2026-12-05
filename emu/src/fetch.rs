//! Asynchronous HTTP and HTTPS requests on the host, for the guest browser.
//!
//! The guest starts a request (method, URL, headers, body), keeps running while a host thread does
//! the transfer through WinHTTP (which brings TLS with Windows' own certificate store), and polls
//! for the result. Redirects and cookies are switched off here: the guest browser follows
//! redirects and keeps the cookie jar itself, so it sees every hop and stays in charge. Bodies come
//! back exactly as sent on the wire minus transfer framing, so `Content-Encoding` is the guest's
//! to decode.

use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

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
    fn WinHttpReadData(request: *mut c_void, buffer: *mut c_void, wanted: u32, read: *mut u32) -> i32;
    fn WinHttpQueryDataAvailable(request: *mut c_void, available: *mut u32) -> i32;
    fn WinHttpCloseHandle(handle: *mut c_void) -> i32;
}

const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:121.0) Gecko/20100101 Firefox/121.0";
const FLAG_SECURE: u32 = 0x0080_0000;
const OPTION_DISABLE_FEATURE: u32 = 63;
const DISABLE_COOKIES: u32 = 0x1;
const DISABLE_COOKIES_AND_REDIRECTS: u32 = 0x1 | 0x2;
const ADD_OR_REPLACE: u32 = 0x2000_0000 | 0x8000_0000;
const QUERY_STATUS_CODE_NUMBER: u32 = 19 | 0x2000_0000;
const QUERY_CONTENT_LENGTH_NUMBER: u32 = 5 | 0x2000_0000;
const QUERY_RAW_HEADERS_CRLF: u32 = 22;
const MAX_BODY: usize = 64 * 1024 * 1024;

fn wide(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().chain(std::iter::once(0)).collect()
}

/// A WinHTTP handle that closes itself.
struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

fn session() -> *mut c_void {
    static SESSION: OnceLock<usize> = OnceLock::new();
    *SESSION.get_or_init(|| unsafe {
        let session = WinHttpOpen(wide(USER_AGENT).as_ptr(), 0, std::ptr::null(), std::ptr::null(), 0);
        if !session.is_null() {
            WinHttpSetTimeouts(session, 10_000, 10_000, 15_000, 20_000);
        }
        session as usize
    }) as *mut c_void
}

#[derive(Default)]
pub struct Reply {
    pub status: u16,
    /// Response header lines (`Name: value`, one per line, no status line).
    pub headers: Vec<u8>,
    pub body: Vec<u8>,
}

#[derive(Default)]
pub struct Job {
    pub done: AtomicBool,
    pub failed: AtomicBool,
    pub cancel: AtomicBool,
    pub received: AtomicU64,
    pub total: AtomicU64,
    pub result: Mutex<Reply>,
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Starts a request from the guest's blob: `method NUL url NUL headers NUL` then a little-endian
/// `u32` body length and the body. Headers are `Name: value` lines.
pub fn start(blob: &[u8]) -> Option<Arc<Job>> {
    let mut parts = blob.splitn(4, |b| *b == 0);
    let method = text(parts.next()?);
    let url = text(parts.next()?);
    eprintln!("fetch: start {} {}", method, url);
    let headers = text(parts.next()?);
    let rest = parts.next()?;
    let length = u32::from_le_bytes(rest.get(..4)?.try_into().ok()?) as usize;
    let body = rest.get(4..4 + length)?.to_vec();
    let job = Arc::new(Job::default());
    let worker = job.clone();
    std::thread::spawn(move || {
        if run(&worker, &method, &url, &headers, &body).is_none() {
            worker.failed.store(true, Ordering::SeqCst);
        }
        worker.done.store(true, Ordering::SeqCst);
    });
    Some(job)
}

fn run(job: &Job, method: &str, url: &str, headers: &str, body: &[u8]) -> Option<()> {
    let (secure, rest) = match (url.strip_prefix("https://"), url.strip_prefix("http://")) {
        (Some(rest), _) => (true, rest),
        (_, Some(rest)) => (false, rest),
        _ => return None,
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let path = match tail.chars().next() {
        None | Some('#') => "/".to_string(),
        Some('?') => format!("/{tail}"),
        _ => tail.to_string(),
    };
    let path = path.split('#').next().unwrap_or("/").to_string();
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let (host, port) = match host_port.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => (host, port.parse::<u16>().ok()?),
        _ => (host_port, if secure { 443 } else { 80 }),
    };
    let host = host.trim_matches(['[', ']']);

    // Edges (cloudflare in particular) sometimes close a connection mid-body, and winhttp
    // reports that as a clean end of stream - indistinguishable from a finished transfer.
    // The only reliable detector is the content length, so a truncated transfer is resumed
    // with a Range request rather than delivered incomplete. Chunked replies carry no length;
    // for them end of stream has to be trusted, exactly as before.
    let mut expected: u64 = 0;
    let mut received_len: usize = 0;
    let mut resumes = 0;
    loop {
        let outcome = unsafe { attempt(job, method, host, port, secure, &path, headers, body, received_len, &mut expected, &mut received_len) };
        match outcome {
            Attempt::Done => return Some(()),
            Attempt::Failed => return None,
            Attempt::Truncated => {
                if expected == 0 || !body.is_empty() || resumes >= 8 {
                    // Unknown length, a method with a payload, or too many restarts: deliver
                    // what arrived rather than spinning on a server that will never comply.
                    return Some(());
                }
                resumes += 1;
                eprintln!("fetch: truncated at {received_len}/{expected}, resuming (try {resumes})");
            }
        }
    }
}

enum Attempt {
    Done,
    Failed,
    Truncated,
}

/// One connection's worth of the transfer. When `skip` is nonzero the request asks for
/// `Range: bytes=skip-` and the response must be a 206 for the bytes to be appended.
#[allow(clippy::too_many_arguments)]
unsafe fn attempt(job: &Job, method: &str, host: &str, port: u16, secure: bool, path: &str, headers: &str, body: &[u8], skip: usize, expected: &mut u64, received_len: &mut usize) -> Attempt {
    let session = session();
    if session.is_null() {
        return Attempt::Failed;
    }
    let connect = Handle(WinHttpConnect(session, wide(host).as_ptr(), port, 0));
    if connect.0.is_null() {
        return Attempt::Failed;
    }
    let request = Handle(WinHttpOpenRequest(connect.0, wide(method).as_ptr(), wide(path).as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null(), if secure { FLAG_SECURE } else { 0 }));
    if request.0.is_null() {
        return Attempt::Failed;
    }
    // The page loader leaves redirects to the guest, because its address bar and history
    // must follow every hop. Image requests send an internal header to let the host follow
    // them: a signed CDN redirect is not a navigation.
    let follow = headers.lines().any(|line| line.trim().eq_ignore_ascii_case("x-tinyweb-follow: 1"));
    let features = if follow { DISABLE_COOKIES } else { DISABLE_COOKIES_AND_REDIRECTS };
    WinHttpSetOption(request.0, OPTION_DISABLE_FEATURE, &features as *const u32 as *const c_void, 4);
    let mut lines = headers
        .lines()
        .filter(|line| !line.trim().to_ascii_lowercase().starts_with("x-tinyweb-follow:"))
        .collect::<Vec<_>>()
        .join("\r\n");
    if skip > 0 {
        if !lines.is_empty() {
            lines.push_str("\r\n");
        }
        lines.push_str(&format!("Range: bytes={skip}-"));
    }
    if !lines.is_empty() {
        lines.push_str("\r\n");
        WinHttpAddRequestHeaders(request.0, wide(&lines).as_ptr(), u32::MAX, ADD_OR_REPLACE);
    }
    let optional = if body.is_empty() { std::ptr::null() } else { body.as_ptr() as *const c_void };
    if WinHttpSendRequest(request.0, std::ptr::null(), 0, optional, body.len() as u32, body.len() as u32, 0) == 0 || WinHttpReceiveResponse(request.0, std::ptr::null_mut()) == 0 {
        return Attempt::Failed;
    }
    let mut code = [0u8; 4];
    let (mut length, mut index) = (4u32, 0u32);
    if WinHttpQueryHeaders(request.0, QUERY_STATUS_CODE_NUMBER, std::ptr::null(), code.as_mut_ptr() as *mut c_void, &mut length, &mut index) == 0 {
        return Attempt::Failed;
    }
    let status = u32::from_le_bytes(code) as u16;
    // The first call only learns how big the header block is.
    let (mut needed, mut index) = (0u32, 0u32);
    WinHttpQueryHeaders(request.0, QUERY_RAW_HEADERS_CRLF, std::ptr::null(), std::ptr::null_mut(), &mut needed, &mut index);
    let mut raw = vec![0u16; needed as usize / 2 + 1];
    let (mut size, mut index) = ((raw.len() * 2) as u32, 0u32);
    let block = if WinHttpQueryHeaders(request.0, QUERY_RAW_HEADERS_CRLF, std::ptr::null(), raw.as_mut_ptr() as *mut c_void, &mut size, &mut index) != 0 {
        String::from_utf16_lossy(&raw[..(size as usize / 2).min(raw.len())])
    } else {
        String::new()
    };
    if skip > 0 && status != 206 {
        // The server will not resume: appending a fresh 200 body would corrupt the stream.
        eprintln!("fetch: range request answered {status}, cannot resume");
        return Attempt::Truncated;
    }
    // The content length is parsed from the raw headers because the numeric query proves
    // unreliable on some edges. Only the first (non-range) reply carries the full length.
    if skip == 0 {
        for line in block.lines() {
            if line.to_ascii_lowercase().starts_with("content-length:") {
                if let Ok(value) = line[15..].trim().parse::<u64>() {
                    *expected = value;
                    job.total.store(value, Ordering::SeqCst);
                }
            }
        }
    }
    let lines = block.split_once("\r\n").map_or("", |(_, rest)| rest).trim_end_matches(['\r', '\n', '\0']).replace("\r\n", "\n");
    // The head lands as soon as it is known and every chunk is appended to the shared reply
    // the moment it arrives, so a guest reading the job sees the response as a stream rather
    // than only once it has finished.
    if skip == 0 {
        let mut reply = match job.result.lock() {
            Ok(reply) => reply,
            Err(_) => return Attempt::Failed,
        };
        reply.status = status;
        reply.headers = lines.into_bytes();
    }
    // Query-then-read: WinHttpReadData blocks until it can fill the whole requested amount,
    // which would hide a streaming transfer until its end. QueryDataAvailable blocks until
    // some data is present and says how much, so every chunk lands the moment it arrives
    // without costing fast downloads anything.
    loop {
        if job.cancel.load(Ordering::SeqCst) {
            return Attempt::Failed;
        }
        let mut available = 0u32;
        if WinHttpQueryDataAvailable(request.0, &mut available) == 0 {
            eprintln!("fetch: query error at {received_len}");
            return if *expected > 0 && (*received_len as u64) < *expected { Attempt::Truncated } else { Attempt::Failed };
        }
        if available == 0 {
            break;
        }
        let mut chunk = vec![0u8; available as usize];
        let mut read = 0u32;
        if WinHttpReadData(request.0, chunk.as_mut_ptr() as *mut c_void, available, &mut read) == 0 || read == 0 {
            eprintln!("fetch: read error at {received_len}");
            return if *expected > 0 && (*received_len as u64) < *expected { Attempt::Truncated } else { Attempt::Failed };
        }
        if let Ok(mut reply) = job.result.lock() {
            reply.body.extend_from_slice(&chunk[..read as usize]);
        }
        *received_len += read as usize;
        job.received.store(*received_len as u64, Ordering::SeqCst);
        if *received_len > MAX_BODY {
            break;
        }
    }
    if *expected > 0 && (*received_len as u64) < *expected {
        eprintln!("fetch: premature eof at {received_len}/{expected}");
        return Attempt::Truncated;
    }
    eprintln!("fetch: done received={received_len} clean");
    Attempt::Done
}
