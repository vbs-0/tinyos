//! Host-assisted web view: drives the PC's Chrome or Edge in the background over the DevTools
//! protocol and keeps its latest picture for the guest's Browser window, like the host HTTPS
//! offload. It only exists in the emulator; on real hardware TinyOS falls back to its own
//! engines (the text Browser and NetSurf).
//!
//! Only std is used: a minimal WebSocket client, string scanning instead of a JSON parser, and
//! `miniz_oxide` to inflate the PNG screenshots.

use std::ffi::c_void;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::windows::io::AsRawHandle;
use std::path::PathBuf;
use std::process::{Child, Command as Process, Stdio};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The latest picture of the page, one `0x00RRGGBB` word per pixel.
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u32>,
    pub seq: u64,
    pub loading: bool,
    /// The browser could not be started or died; the guest falls back to its own engines.
    pub failed: bool,
    /// Address of the page being shown, so the guest's address bar follows links and redirects.
    pub url: String,
}

pub static FRAME: Mutex<Frame> = Mutex::new(Frame { width: 0, height: 0, pixels: Vec::new(), seq: 0, loading: false, failed: false, url: String::new() });

/// Copies the address of the page into `out`; returns its length.
pub fn copy_url(out: &mut [u8]) -> i64 {
    let frame = FRAME.lock().unwrap();
    let length = frame.url.len().min(out.len());
    out[..length].copy_from_slice(&frame.url.as_bytes()[..length]);
    length as i64
}

/// Copies the newest picture into guest memory (as little-endian words). Returns -1 when the web
/// view is unavailable, 0 when nothing is newer than `last_seq`, otherwise
/// `seq << 25 | loading << 24 | width << 12 | height`.
pub fn copy_frame(out: &mut [u8], capacity_words: usize, last_seq: u64) -> i64 {
    touch();
    let frame = FRAME.lock().unwrap();
    if frame.failed {
        return -1;
    }
    if frame.seq <= last_seq || frame.width == 0 {
        return 0;
    }
    let words = (frame.width * frame.height).min(capacity_words).min(out.len() / 4);
    for (slot, pixel) in out.chunks_exact_mut(4).zip(&frame.pixels[..words]) {
        slot.copy_from_slice(&pixel.to_le_bytes());
    }
    ((frame.seq as i64) << 25) | ((frame.loading as i64) << 24) | ((frame.width as i64) << 12) | frame.height as i64
}
static SENDER: Mutex<Option<Sender<Event>>> = Mutex::new(None);
static POLLED: Mutex<Option<Instant>> = Mutex::new(None);

/// Records that someone is looking at the picture.
fn touch() {
    *POLLED.lock().unwrap() = Some(Instant::now());
}

enum Event {
    Command(Command),
    Message(String),
    Closed(String),
}

enum Command {
    Navigate(String),
    Mouse { kind: &'static str, x: i32, y: i32, button: &'static str, delta: i32 },
    Key { code: u32 },
    Resize { width: usize, height: usize },
    Back,
    Reload,
}

fn send(command: Command) {
    let mut sender = SENDER.lock().unwrap();
    if sender.is_none() {
        let (tx, rx) = channel();
        *sender = Some(tx.clone());
        std::thread::spawn(move || {
            if let Err(error) = run(rx, tx) {
                eprintln!("emu: web view stopped: {error}");
                FRAME.lock().unwrap().failed = true;
            }
        });
    }
    let _ = sender.as_ref().unwrap().send(Event::Command(command));
}

pub fn navigate(url: &str) {
    send(Command::Navigate(url.to_string()));
}

/// kind: 0 move, 1 left down, 2 left up, 3 wheel (delta = notches, positive scrolls up).
pub fn mouse(kind: u32, x: i32, y: i32, delta: i32) {
    let (kind, button) = match kind {
        1 => ("mousePressed", "left"),
        2 => ("mouseReleased", "left"),
        3 => ("mouseWheel", "none"),
        _ => ("mouseMoved", "none"),
    };
    send(Command::Mouse { kind, x, y, button, delta });
}

pub fn key(code: u32) {
    send(Command::Key { code });
}

pub fn resize(width: usize, height: usize) {
    send(Command::Resize { width, height });
}

pub fn back() {
    send(Command::Back);
}

pub fn reload() {
    send(Command::Reload);
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateJobObjectW(attributes: *mut c_void, name: *const u16) -> *mut c_void;
    fn SetInformationJobObject(job: *mut c_void, class: i32, info: *const c_void, length: u32) -> i32;
    fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
}

/// Puts the browser, and every process it starts, in a job that dies with the emulator, so a
/// crash or a closed window never leaves headless browsers running.
fn kill_with_emulator(process: &Child) {
    unsafe {
        let job = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
        if job.is_null() {
            return;
        }
        let mut limits = [0u8; 144]; // JOBOBJECT_EXTENDED_LIMIT_INFORMATION
        limits[16..20].copy_from_slice(&0x2000u32.to_le_bytes()); // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        SetInformationJobObject(job, 9, limits.as_ptr() as *const c_void, limits.len() as u32);
        AssignProcessToJobObject(job, process.as_raw_handle() as *mut c_void);
        // The handle stays open until the emulator exits; Windows then closes the job.
    }
}

fn browser_path() -> Option<PathBuf> {
    // Set TINYOS_NO_WEBVIEW to keep the Browser on TinyOS's own text renderer.
    if std::env::var_os("TINYOS_NO_WEBVIEW").is_some() {
        return None;
    }
    let roots = ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"];
    let relative = ["Google\\Chrome\\Application\\chrome.exe", "Microsoft\\Edge\\Application\\msedge.exe"];
    for root in roots {
        if let Ok(base) = std::env::var(root) {
            for tail in relative {
                let path = PathBuf::from(&base).join(tail);
                if path.exists() {
                    return Some(path);
                }
            }
        }
    }
    None
}

// ---------------------------------------------------------------- WebSocket

struct Socket {
    stream: TcpStream,
    buffer: Vec<u8>,
}

impl Socket {
    fn connect(port: u16, path: &str) -> Result<Socket, String> {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).map_err(|e| e.to_string())?;
        stream.set_nodelay(true).ok();
        let key = "dGlueW9zLXdlYnZpZXctMQ==";
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).map_err(|e| e.to_string())?;
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte).map_err(|e| e.to_string())?;
            head.push(byte[0]);
        }
        if !head.starts_with(b"HTTP/1.1 101") {
            return Err("websocket handshake refused".into());
        }
        stream.set_read_timeout(Some(Duration::from_millis(20))).ok();
        Ok(Socket { stream, buffer: Vec::new() })
    }

    fn send(&mut self, text: &str) -> std::io::Result<()> {
        let data = text.as_bytes();
        let mut frame = vec![0x81u8];
        let mask = [0x12u8, 0x34, 0x56, 0x78];
        match data.len() {
            n if n < 126 => frame.push(0x80 | n as u8),
            n if n < 65536 => {
                frame.push(0x80 | 126);
                frame.extend_from_slice(&(n as u16).to_be_bytes());
            }
            n => {
                frame.push(0x80 | 127);
                frame.extend_from_slice(&(n as u64).to_be_bytes());
            }
        }
        frame.extend_from_slice(&mask);
        frame.extend(data.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        self.stream.write_all(&frame)
    }

    /// One complete text message, or None when nothing arrived within the read timeout.
    fn receive(&mut self) -> Result<Option<String>, String> {
        let mut message = Vec::new();
        loop {
            let (header, opcode, fin) = match self.frame_header()? {
                Some(parts) => parts,
                None => return Ok(None),
            };
            let payload = self.take(header)?;
            match opcode {
                0x8 => return Err("websocket closed".into()),
                0x9 => {} // ping: the browser does not need a pong to keep a localhost socket
                _ => message.extend_from_slice(&payload),
            }
            if fin && opcode != 0x9 {
                return Ok(Some(String::from_utf8_lossy(&message).into_owned()));
            }
        }
    }

    fn fill(&mut self, wanted: usize, patient: bool) -> Result<bool, String> {
        let deadline = Instant::now() + Duration::from_secs(30);
        while self.buffer.len() < wanted {
            let mut chunk = vec![0u8; 1 << 16];
            match self.stream.read(&mut chunk) {
                Ok(0) => return Err("websocket closed".into()),
                Ok(n) => self.buffer.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut => {
                    if !patient && self.buffer.is_empty() {
                        return Ok(false);
                    }
                    if Instant::now() > deadline {
                        return Err("websocket stalled".into());
                    }
                }
                Err(e) => return Err(e.to_string()),
            }
        }
        Ok(true)
    }

    /// Reads a frame header; returns the payload length, opcode and FIN bit.
    fn frame_header(&mut self) -> Result<Option<(usize, u8, bool)>, String> {
        if !self.fill(2, false)? {
            return Ok(None);
        }
        let (b0, b1) = (self.buffer[0], self.buffer[1]);
        let mut length = (b1 & 0x7F) as usize;
        let mut header = 2;
        if length == 126 {
            self.fill(4, true)?;
            length = u16::from_be_bytes([self.buffer[2], self.buffer[3]]) as usize;
            header = 4;
        } else if length == 127 {
            self.fill(10, true)?;
            length = u64::from_be_bytes(self.buffer[2..10].try_into().unwrap()) as usize;
            header = 10;
        }
        self.buffer.drain(..header);
        Ok(Some((length, b0 & 0x0F, b0 & 0x80 != 0)))
    }

    fn take(&mut self, length: usize) -> Result<Vec<u8>, String> {
        self.fill(length, true)?;
        Ok(self.buffer.drain(..length).collect())
    }
}

// ---------------------------------------------------------------- decoding

fn base64_decode(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        } as u32;
        acc = (acc << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

/// Decodes an 8-bit RGB or RGBA PNG into `0x00RRGGBB` words.
pub fn decode_png(data: &[u8]) -> Option<(usize, usize, Vec<u32>)> {
    if data.len() < 33 || &data[..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let (mut width, mut height, mut channels) = (0usize, 0usize, 0usize);
    let mut compressed = Vec::new();
    let mut at = 8;
    while at + 8 <= data.len() {
        let length = u32::from_be_bytes(data[at..at + 4].try_into().ok()?) as usize;
        let kind = &data[at + 4..at + 8];
        let body = data.get(at + 8..at + 8 + length)?;
        match kind {
            b"IHDR" => {
                width = u32::from_be_bytes(body[0..4].try_into().ok()?) as usize;
                height = u32::from_be_bytes(body[4..8].try_into().ok()?) as usize;
                if body[8] != 8 || body[12] != 0 {
                    return None;
                }
                channels = match body[9] {
                    2 => 3,
                    6 => 4,
                    _ => return None,
                };
            }
            b"IDAT" => compressed.extend_from_slice(body),
            b"IEND" => break,
            _ => {}
        }
        at += 12 + length;
    }
    if width == 0 || height == 0 {
        return None;
    }
    let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&compressed).ok()?;
    let stride = width * channels;
    if raw.len() < (stride + 1) * height {
        return None;
    }
    let mut lines = vec![0u8; stride * height];
    for row in 0..height {
        let filter = raw[row * (stride + 1)];
        let source = &raw[row * (stride + 1) + 1..(row + 1) * (stride + 1)];
        for i in 0..stride {
            let left = if i >= channels { lines[row * stride + i - channels] as i32 } else { 0 };
            let up = if row > 0 { lines[(row - 1) * stride + i] as i32 } else { 0 };
            let up_left = if row > 0 && i >= channels { lines[(row - 1) * stride + i - channels] as i32 } else { 0 };
            let predicted = match filter {
                0 => 0,
                1 => left,
                2 => up,
                3 => (left + up) / 2,
                4 => {
                    let p = left + up - up_left;
                    let (da, db, dc) = ((p - left).abs(), (p - up).abs(), (p - up_left).abs());
                    if da <= db && da <= dc { left } else if db <= dc { up } else { up_left }
                }
                _ => return None,
            };
            lines[row * stride + i] = source[i].wrapping_add(predicted as u8);
        }
    }
    let pixels = lines
        .chunks_exact(channels)
        .map(|p| ((p[0] as u32) << 16) | ((p[1] as u32) << 8) | p[2] as u32)
        .collect();
    Some((width, height, pixels))
}

// ---------------------------------------------------------------- the browser

fn field<'a>(json: &'a str, name: &str) -> Option<&'a str> {
    let marker = format!("\"{name}\":\"");
    let start = json.find(&marker)? + marker.len();
    json[start..].find('"').map(|end| &json[start..start + end])
}

fn json_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

struct Chrome {
    process: Child,
    socket: Socket,
    next_id: u64,
    loaded: bool,
    width: usize,
    height: usize,
    capture_id: Option<u64>,
    url_id: Option<u64>,
    url: String,
    changed: bool,
}

impl Drop for Chrome {
    fn drop(&mut self) {
        let _ = self.process.kill();
    }
}

impl Chrome {
    fn start(width: usize, height: usize) -> Result<Chrome, String> {
        let exe = browser_path().ok_or("Chrome or Edge was not found on this PC")?;
        eprintln!("emu: web view uses {}", exe.display());
        let port = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?.local_addr().map_err(|e| e.to_string())?.port();
        // Cookies and sign-ins persist between runs; tests point TINYOS_WEBVIEW_PROFILE elsewhere.
        let profile = match std::env::var_os("TINYOS_WEBVIEW_PROFILE") {
            Some(path) => PathBuf::from(path),
            None => std::env::var_os("LOCALAPPDATA")
                .map(|base| PathBuf::from(base).join("TinyOS").join("web-profile"))
                .unwrap_or_else(|| std::env::temp_dir().join("tinyos-web-profile")),
        };
        let process = Process::new(exe)
            .args([
                "--headless=new".to_string(),
                format!("--remote-debugging-port={port}"),
                format!("--user-data-dir={}", profile.display()),
                format!("--window-size={width},{height}"),
                "--hide-scrollbars".into(),
                "--disable-blink-features=AutomationControlled".into(),
                "--no-first-run".into(),
                "--disable-gpu".into(),
                "--mute-audio".into(),
                "about:blank".into(),
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        kill_with_emulator(&process);
        let mut path = None;
        for _ in 0..150 {
            if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) {
                stream.set_read_timeout(Some(Duration::from_secs(2))).ok();
                let _ = stream.write_all(format!("GET /json/list HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").as_bytes());
                let mut body = String::new();
                let _ = stream.read_to_string(&mut body);
                if body.contains("\"type\": \"page\"") || body.contains("\"type\":\"page\"") {
                    if let Some(start) = body.find("ws://127.0.0.1:") {
                        let end = body[start..].find('"').unwrap_or(0);
                        path = Some(body[start + "ws://127.0.0.1:".len()..start + end].to_string());
                        break;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let path = path.ok_or("the browser did not open its debugging port")?;
        let path = path.split_once('/').map(|(_, rest)| format!("/{rest}")).ok_or("bad debugger address")?;
        let socket = Socket::connect(port, &path)?;
        let mut chrome = Chrome { process, socket, next_id: 0, loaded: false, width, height, capture_id: None, url_id: None, url: String::new(), changed: false };
        chrome.call("Page.enable", "{}")?;
        // Headless Chrome announces itself as "HeadlessChrome", which sites such as Google treat
        // as a robot; present the same browser as the one a person would run.
        let version = chrome.call("Browser.getVersion", "{}")?;
        if let Some(agent) = field(&version, "userAgent") {
            let agent = agent.replace("HeadlessChrome", "Chrome");
            let full = field(&version, "product").and_then(|product| product.split('/').nth(1)).unwrap_or("120.0.0.0").to_string();
            let major = full.split('.').next().unwrap_or("120").to_string();
            // Client hints must agree with the user agent or the page still sees a different browser.
            let metadata = format!(
                "{{\"brands\":[{{\"brand\":\"Chromium\",\"version\":\"{major}\"}},{{\"brand\":\"Google Chrome\",\"version\":\"{major}\"}},{{\"brand\":\"Not.A/Brand\",\"version\":\"24\"}}],\"fullVersion\":\"{full}\",\"platform\":\"Windows\",\"platformVersion\":\"10.0.0\",\"architecture\":\"x86\",\"model\":\"\",\"mobile\":false}}"
            );
            chrome.call(
                "Emulation.setUserAgentOverride",
                &format!("{{\"userAgent\":{},\"acceptLanguage\":\"en-US,en;q=0.9\",\"userAgentMetadata\":{metadata}}}", json_string(&agent)),
            )?;
        }
        chrome.resize(width, height)?;
        Ok(chrome)
    }

    /// Sends a command and waits for its reply. Only used while the browser starts up.
    fn call(&mut self, method: &str, params: &str) -> Result<String, String> {
        let id = self.fire(method, params)?;
        let deadline = Instant::now() + Duration::from_secs(30);
        let marker = format!("{{\"id\":{id},");
        let marker_end = format!("{{\"id\":{id}}}");
        while Instant::now() < deadline {
            if let Some(message) = self.socket.receive()? {
                if message.contains("Page.loadEventFired") {
                    self.loaded = true;
                }
                if message.starts_with(&marker) || message.starts_with(&marker_end) {
                    return Ok(message);
                }
            }
        }
        Err(format!("{method} timed out"))
    }

    /// Sends a command without waiting; its reply, if it matters, is matched by id later.
    fn fire(&mut self, method: &str, params: &str) -> Result<u64, String> {
        self.next_id += 1;
        let id = self.next_id;
        self.socket.send(&format!("{{\"id\":{id},\"method\":\"{method}\",\"params\":{params}}}")).map_err(|e| e.to_string())?;
        Ok(id)
    }

    fn resize(&mut self, width: usize, height: usize) -> Result<(), String> {
        self.width = width;
        self.height = height;
        self.fire(
            "Emulation.setDeviceMetricsOverride",
            &format!("{{\"width\":{width},\"height\":{height},\"deviceScaleFactor\":1,\"mobile\":false}}"),
        )?;
        Ok(())
    }

    /// Asks for a picture (and the page address). The answers arrive as messages.
    fn start_capture(&mut self) -> Result<(), String> {
        self.capture_id = Some(self.fire("Page.captureScreenshot", "{\"format\":\"png\",\"optimizeForSpeed\":true}")?);
        if self.url_id.is_none() {
            self.url_id = Some(self.fire("Runtime.evaluate", "{\"expression\":\"location.href\",\"returnByValue\":true}")?);
        }
        Ok(())
    }

    /// Handles one message from the browser: the load event, a picture or the page address.
    fn on_message(&mut self, message: &str) {
        if message.contains("\"method\":\"Page.loadEventFired\"") {
            self.loaded = true;
            self.changed = true;
        }
        if let Some(id) = self.capture_id {
            if message.starts_with(&format!("{{\"id\":{id},")) {
                self.capture_id = None;
                if let Some(data) = field(message, "data") {
                    if let Some((width, height, pixels)) = decode_png(&base64_decode(&data.replace("\\/", "/"))) {
                        self.publish(width, height, pixels);
                    }
                }
                return;
            }
        }
        if let Some(id) = self.url_id {
            if message.starts_with(&format!("{{\"id\":{id},")) {
                self.url_id = None;
                if let Some(value) = field(message, "value") {
                    let url = value.replace("\\u0026", "&").replace("\\/", "/");
                    if url != self.url {
                        self.url = url;
                        self.changed = true;
                    }
                }
            }
        }
    }

    /// Makes a picture visible to the guest. An unchanged page does not wake it.
    fn publish(&mut self, width: usize, height: usize, pixels: Vec<u32>) {
        let loading = !self.loaded;
        let mut frame = FRAME.lock().unwrap();
        if frame.width == width && frame.height == height && frame.loading == loading && frame.url == self.url && frame.pixels == pixels {
            return;
        }
        frame.width = width;
        frame.height = height;
        frame.pixels = pixels;
        frame.loading = loading;
        frame.url = self.url.clone();
        frame.seq += 1;
    }

    fn key(&mut self, code: u32) -> Result<(), String> {
        let (key, code_name, vk, text): (String, &str, u32, String) = match code {
            0x0A | 0x0D => ("Enter".into(), "Enter", 13, "\r".into()),
            0x08 | 0x7F => ("Backspace".into(), "Backspace", 8, String::new()),
            0x09 => ("Tab".into(), "Tab", 9, String::new()),
            0x1B => ("Escape".into(), "Escape", 27, String::new()),
            0x81 => ("ArrowUp".into(), "ArrowUp", 38, String::new()),
            0x82 => ("ArrowDown".into(), "ArrowDown", 40, String::new()),
            0x83 => ("ArrowLeft".into(), "ArrowLeft", 37, String::new()),
            0x84 => ("ArrowRight".into(), "ArrowRight", 39, String::new()),
            0x20..=0x7E => {
                let c = code as u8 as char;
                (c.to_string(), "", c.to_ascii_uppercase() as u32, c.to_string())
            }
            _ => return Ok(()),
        };
        let text_part = if text.is_empty() { String::new() } else { format!(",\"text\":{}", json_string(&text)) };
        let common = format!("\"key\":{},\"code\":{},\"windowsVirtualKeyCode\":{vk}", json_string(&key), json_string(code_name));
        self.fire("Input.dispatchKeyEvent", &format!("{{\"type\":\"keyDown\",{common}{text_part}}}"))?;
        self.fire("Input.dispatchKeyEvent", &format!("{{\"type\":\"keyUp\",{common}}}"))?;
        Ok(())
    }

    /// Carries out one command from the guest. True when the page may now look different.
    fn handle(&mut self, command: Command) -> Result<bool, String> {
        match command {
            Command::Navigate(url) => {
                self.loaded = false;
                self.fire("Page.navigate", &format!("{{\"url\":{}}}", json_string(&url)))?;
            }
            Command::Mouse { kind, x, y, button, delta } => {
                let wheel = if kind == "mouseWheel" { format!(",\"deltaX\":0,\"deltaY\":{}", -delta * 100) } else { String::new() };
                let click = if kind == "mouseMoved" || kind == "mouseWheel" { 0 } else { 1 };
                self.fire(
                    "Input.dispatchMouseEvent",
                    &format!("{{\"type\":\"{kind}\",\"x\":{x},\"y\":{y},\"button\":\"{button}\",\"clickCount\":{click}{wheel}}}"),
                )?;
            }
            Command::Key { code } => self.key(code)?,
            Command::Resize { width, height } => {
                if (width, height) == (self.width, self.height) {
                    return Ok(false);
                }
                self.resize(width, height)?;
            }
            Command::Back => {
                self.fire("Runtime.evaluate", "{\"expression\":\"history.back()\"}")?;
            }
            Command::Reload => {
                self.loaded = false;
                self.fire("Page.reload", "{}")?;
            }
        }
        Ok(true)
    }
}

/// The browser thread. A reader thread turns the browser's messages into events, so a command from
/// the guest and an answer from the browser both wake this loop at once, and nothing waits for a
/// screenshot: input is sent the moment it arrives and pictures are taken back to back while the
/// page is changing.
fn run(events: std::sync::mpsc::Receiver<Event>, sender: Sender<Event>) -> Result<(), String> {
    let mut chrome = Chrome::start(1000, 600)?;
    let reader = chrome.socket.stream.try_clone().map_err(|e| e.to_string())?;
    let leftover = std::mem::take(&mut chrome.socket.buffer);
    std::thread::spawn(move || {
        let mut socket = Socket { stream: reader, buffer: leftover };
        loop {
            match socket.receive() {
                Ok(Some(message)) => {
                    if sender.send(Event::Message(message)).is_err() {
                        return;
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    let _ = sender.send(Event::Closed(error));
                    return;
                }
            }
        }
    });

    let mut active_until = Instant::now();
    let mut last_capture = Instant::now() - Duration::from_secs(10);
    let mut dirty = true;
    loop {
        let mut batch = Vec::new();
        match events.recv_timeout(Duration::from_millis(15)) {
            Ok(event) => batch.push(event),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
        while let Ok(event) = events.try_recv() {
            batch.push(event);
        }
        for event in batch {
            match event {
                Event::Command(command) => {
                    if chrome.handle(command)? {
                        dirty = true;
                        active_until = Instant::now() + Duration::from_millis(700);
                    }
                }
                Event::Message(message) => chrome.on_message(&message),
                Event::Closed(error) => return Err(error),
            }
        }
        if chrome.changed {
            chrome.changed = false;
            dirty = true;
            active_until = active_until.max(Instant::now() + Duration::from_millis(300));
        }
        // Only keep refreshing the picture while the guest is looking at it.
        let watched = POLLED.lock().unwrap().is_some_and(|at| at.elapsed() < Duration::from_secs(3));
        let now = Instant::now();
        if chrome.capture_id.is_none() && watched {
            let active = now < active_until || !chrome.loaded;
            if dirty || active || now.duration_since(last_capture) > Duration::from_millis(1500) {
                dirty = false;
                last_capture = now;
                chrome.start_capture()?;
            }
        }
    }
}

/// `emu --webbench`: scrolls a long page and reports how quickly pictures reach the guest.
pub fn bench() -> Result<(), String> {
    navigate("https://www.gnu.org/licenses/gpl-3.0.html");
    let start = Instant::now();
    loop {
        touch();
        std::thread::sleep(Duration::from_millis(100));
        let frame = FRAME.lock().unwrap();
        if frame.failed {
            return Err("the web view could not start".into());
        }
        if frame.seq >= 1 && !frame.loading {
            break;
        }
        if start.elapsed() > Duration::from_secs(30) {
            return Err("no picture arrived".into());
        }
    }
    std::thread::sleep(Duration::from_millis(1000));
    // Latency: one wheel notch at a time, until the picture changes.
    let mut latencies = Vec::new();
    for _ in 0..6 {
        let seq = FRAME.lock().unwrap().seq;
        let sent = Instant::now();
        mouse(3, 500, 300, -1);
        while sent.elapsed() < Duration::from_millis(800) {
            touch();
            std::thread::sleep(Duration::from_millis(1));
            if FRAME.lock().unwrap().seq > seq {
                latencies.push(sent.elapsed().as_millis());
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(900));
    }
    // Throughput: a steady scroll, one notch every 40 ms for three seconds.
    let before = FRAME.lock().unwrap().seq;
    let begin = Instant::now();
    while begin.elapsed() < Duration::from_secs(3) {
        mouse(3, 500, 300, -1);
        touch();
        std::thread::sleep(Duration::from_millis(40));
    }
    std::thread::sleep(Duration::from_millis(300));
    let seconds = begin.elapsed().as_secs_f32();
    let pictures = FRAME.lock().unwrap().seq - before;
    latencies.sort();
    let median = latencies.get(latencies.len() / 2).copied().unwrap_or(0);
    println!(
        "web view: wheel notch to picture median {median} ms ({} of 6 answered); steady scroll {pictures} pictures in {seconds:.1}s = {:.1}/s",
        latencies.len(),
        pictures as f32 / seconds
    );
    Ok(())
}

/// `emu --webtest <url> <png>`: loads a page and saves what the guest would see.
pub fn self_test(url: &str, path: &str) -> Result<(), String> {
    navigate(url);
    let start = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(200));
        touch();
        let frame = FRAME.lock().unwrap();
        if frame.failed {
            return Err("the web view could not start".into());
        }
        if frame.seq >= 1 && !frame.loading || start.elapsed() > Duration::from_secs(40) {
            if frame.width == 0 {
                return Err("no frame arrived".into());
            }
            let bgrx: Vec<u8> = frame.pixels.iter().flat_map(|p| [*p as u8, (*p >> 8) as u8, (*p >> 16) as u8, 0]).collect();
            crate::shot::write_png(path, &bgrx, frame.width as u32, frame.height as u32).map_err(|e| e.to_string())?;
            println!("web view: {}x{} frame #{} after {:.1}s saved to {path}", frame.width, frame.height, frame.seq, start.elapsed().as_secs_f32());
            return Ok(());
        }
    }
}
