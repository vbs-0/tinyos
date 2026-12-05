//! smoltcp-backed network stack over virtio-net: DHCP, DNS and plain-HTTP GET.
//!
//! The stack lives in statics and is polled from syscalls; nothing here uses interrupts.

use core::arch::x86_64::_rdtsc;

use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet, SocketStorage};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::{dhcpv4, dns, tcp};
use smoltcp::time::Instant;
use smoltcp::wire::{DnsQueryType, EthernetAddress, HardwareAddress, IpAddress, IpCidr, Ipv4Address};

use crate::serial;
use crate::virtio_net;

const TSC_PER_MS: u64 = 2_000_000;

struct Nic;
struct Rx([u8; 1536], usize);
struct Tx;

impl RxToken for Rx {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0[..self.1])
    }
}

impl TxToken for Tx {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        unsafe { virtio_net::transmit(len, f) }
    }
}

impl Device for Nic {
    type RxToken<'a> = Rx;
    type TxToken<'a> = Tx;

    fn receive(&mut self, _: Instant) -> Option<(Rx, Tx)> {
        let mut frame = Rx([0u8; 1536], 0);
        let got = unsafe {
            virtio_net::receive(|data| {
                let n = data.len().min(1536);
                frame.0[..n].copy_from_slice(&data[..n]);
                frame.1 = n;
            })
        };
        if got && frame.1 > 0 { Some((frame, Tx)) } else { None }
    }

    fn transmit(&mut self, _: Instant) -> Option<Tx> {
        Some(Tx)
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ethernet;
        caps.max_transmission_unit = 1514;
        caps
    }
}

struct Stack {
    iface: Interface,
    sockets: SocketSet<'static>,
    dhcp: SocketHandle,
    dns: SocketHandle,
    tcp: SocketHandle,
    start: u64,
    configured: bool,
    port: u16,
}

static mut STACK: Option<Stack> = None;
static mut LOCAL_IP: [u8; 4] = [0; 4];

pub fn ip() -> Option<[u8; 4]> {
    unsafe { if (*(&raw const STACK)).as_ref().map_or(false, |s| s.configured) { Some(LOCAL_IP) } else { None } }
}
static mut SOCKET_STORAGE: [SocketStorage<'static>; 4] = [SocketStorage::EMPTY; 4];
static mut DNS_QUERIES: [Option<dns::DnsQuery>; 1] = [None];
static mut TCP_RX: [u8; 32768] = [0; 32768];
static mut TCP_TX: [u8; 2048] = [0; 2048];

fn print_ip(octets: [u8; 4]) {
    for (i, o) in octets.iter().enumerate() {
        serial::write_dec(*o as u64);
        if i < 3 {
            serial::write_str(".");
        }
    }
}

impl Stack {
    fn now(&self) -> Instant {
        Instant::from_millis(((unsafe { _rdtsc() } - self.start) / TSC_PER_MS) as i64)
    }

    unsafe fn poll(&mut self) {
        let now = self.now();
        let mut nic = Nic;
        self.iface.poll(now, &mut nic, &mut self.sockets);

        let lease = match self.sockets.get_mut::<dhcpv4::Socket>(self.dhcp).poll() {
            Some(dhcpv4::Event::Configured(cfg)) => {
                let mut servers = [IpAddress::Ipv4(Ipv4Address::UNSPECIFIED); 3];
                let mut count = 0;
                for server in cfg.dns_servers.iter().take(3) {
                    servers[count] = IpAddress::Ipv4(*server);
                    count += 1;
                }
                Some((cfg.address, cfg.router, servers, count))
            }
            _ => None,
        };
        if let Some((address, router, servers, count)) = lease {
            self.iface.update_ip_addrs(|addrs| {
                addrs.clear();
                let _ = addrs.push(IpCidr::Ipv4(address));
            });
            if let Some(router) = router {
                let _ = self.iface.routes_mut().add_default_ipv4_route(router);
            }
            self.sockets.get_mut::<dns::Socket>(self.dns).update_servers(&servers[..count]);
            LOCAL_IP = address.address().octets();
            serial::write_str("net: dhcp configured ");
            print_ip(address.address().octets());
            serial::write_str("\n");
            self.configured = true;
        }
    }
}

/// Creates the stack and waits (up to 8 s) for a DHCP lease.
pub unsafe fn init() -> bool {
    if !virtio_net::ready() {
        return false;
    }
    let mut nic = Nic;
    let start = _rdtsc();
    let now = Instant::from_millis(0);
    let iface = Interface::new(
        Config::new(HardwareAddress::Ethernet(EthernetAddress(virtio_net::MAC))),
        &mut nic,
        now,
    );
    let storage = core::slice::from_raw_parts_mut((&raw mut SOCKET_STORAGE) as *mut SocketStorage<'static>, 4);
    let mut sockets = SocketSet::new(storage);
    let dhcp = sockets.add(dhcpv4::Socket::new());
    let queries = core::slice::from_raw_parts_mut((&raw mut DNS_QUERIES) as *mut Option<dns::DnsQuery>, 1);
    let dns = sockets.add(dns::Socket::new(&[], queries));
    let tcp = sockets.add(tcp::Socket::new(
        tcp::SocketBuffer::new(core::slice::from_raw_parts_mut((&raw mut TCP_RX) as *mut u8, 32768)),
        tcp::SocketBuffer::new(core::slice::from_raw_parts_mut((&raw mut TCP_TX) as *mut u8, 2048)),
    ));
    STACK = Some(Stack { iface, sockets, dhcp, dns, tcp, start, configured: false, port: 49152 });

    let stack = (*(&raw mut STACK)).as_mut().unwrap();
    while !stack.configured {
        if stack.now().total_millis() > 8_000 {
            serial::write_str("net: dhcp timeout\n");
            return false;
        }
        stack.poll();
    }
    true
}

pub fn is_up() -> bool {
    unsafe { (*(&raw const STACK)).as_ref().map_or(false, |s| s.configured) }
}

static mut FETCH_BLOB: [u8; 128 * 1024] = [0; 128 * 1024];
static mut FETCH_BOUNCE: [u8; 256 * 1024] = [0; 256 * 1024];

/// Starts an asynchronous HTTP(S) request on the host (emulator only). The request is a blob in the
/// caller's memory: `method NUL url NUL headers NUL`, a little-endian `u32` body length, the body.
/// Returns a job number, or a negative error (`-38` when there is no host to do it).
pub unsafe fn fetch_start(user: *const u8, length: usize) -> i64 {
    if !crate::pv::present() {
        return -38;
    }
    if user.is_null() || length > (*(&raw const FETCH_BLOB)).len() {
        return -7;
    }
    let blob = (&raw mut FETCH_BLOB) as *mut u8;
    core::ptr::copy_nonoverlapping(user, blob, length);
    crate::pv::call(crate::pv::OP_FETCH_START, blob as u64, length as u64, 0, 0)
}

/// `-11` while the request runs, `-5` if the network failed, else `status << 32 | body length`.
pub unsafe fn fetch_poll(job: u64) -> i64 {
    crate::pv::call(crate::pv::OP_FETCH_POLL, job, 0, 0, 0)
}

/// `which`: 0 bytes received so far, 1 content length (0 if unknown), 2 header block length.
pub unsafe fn fetch_info(job: u64, which: u64) -> i64 {
    crate::pv::call(crate::pv::OP_FETCH_INFO, job, which, 0, 0)
}

/// Copies the next bytes of a finished request into `out`: `job_kind` is the job number, plus
/// `1 << 32` for the body (the headers otherwise). Returns the count; 0 means everything was read.
pub unsafe fn fetch_read(job_kind: u64, out: *mut u8, capacity: usize) -> i64 {
    let bounce = (&raw mut FETCH_BOUNCE) as *mut u8;
    let wanted = capacity.min((*(&raw const FETCH_BOUNCE)).len());
    let got = crate::pv::call(crate::pv::OP_FETCH_READ, job_kind, bounce as u64, wanted as u64, 0);
    if got > 0 {
        core::ptr::copy_nonoverlapping(bounce, out, got as usize);
    }
    got
}

pub unsafe fn fetch_close(job: u64) -> i64 {
    crate::pv::call(crate::pv::OP_FETCH_CLOSE, job, 0, 0, 0)
}

/// Websocket open: the blob in user memory is `url NUL protocols`. Returns a slot or negative.
pub unsafe fn ws_open(user: *const u8, length: usize) -> i64 {
    if !crate::pv::present() {
        return -38;
    }
    if user.is_null() || length > (*(&raw const FETCH_BLOB)).len() {
        return -7;
    }
    let blob = (&raw mut FETCH_BLOB) as *mut u8;
    core::ptr::copy_nonoverlapping(user, blob, length);
    crate::pv::call(crate::pv::OP_WS_OPEN, blob as u64, length as u64, 0, 0)
}

/// Sends one frame: `slot_text` is the slot plus `1 << 32` for a text frame (binary otherwise).
pub unsafe fn ws_send(slot_text: u64, user: *const u8, length: usize) -> i64 {
    if user.is_null() || length > (*(&raw const FETCH_BOUNCE)).len() {
        return -7;
    }
    let bounce = (&raw mut FETCH_BOUNCE) as *mut u8;
    core::ptr::copy_nonoverlapping(user, bounce, length);
    crate::pv::call(crate::pv::OP_WS_SEND, slot_text, bounce as u64, length as u64, 0)
}

/// Reads into the oldest pending message. Same bit layout as the host service: bits 0..31 count,
/// 32 is_text, 33 message finished, 34..35 connection state.
pub unsafe fn ws_recv(slot: u64, out: *mut u8, capacity: usize) -> i64 {
    let bounce = (&raw mut FETCH_BOUNCE) as *mut u8;
    let wanted = capacity.min((*(&raw const FETCH_BOUNCE)).len());
    let got = crate::pv::call(crate::pv::OP_WS_RECV, slot, bounce as u64, wanted as u64, 0);
    let count = (got & 0xFFFF_FFFF) as usize;
    if got > 0 && count > 0 {
        core::ptr::copy_nonoverlapping(bounce, out, count);
    }
    got
}

pub unsafe fn ws_close(slot: u64) -> i64 {
    crate::pv::call(crate::pv::OP_WS_CLOSE, slot, 0, 0, 0)
}

/// HTTPS GET through the emulator's host TLS offload (WinHTTP). On real hardware there is
/// no TLS yet, so it fails honestly.
pub unsafe fn get_https(host: &str, path: &str, out: &mut [u8]) -> Result<(u16, usize), &'static str> {
    if !crate::pv::present() {
        return Err("HTTPS needs TLS, which TinyOS does not have on real hardware yet");
    }
    let mut request = [0u8; 2112];
    let mut length = 0usize;
    for part in [host.as_bytes(), &[0u8][..], path.as_bytes(), &[0u8][..]] {
        if length + part.len() > request.len() {
            return Err("url too long");
        }
        request[length..length + part.len()].copy_from_slice(part);
        length += part.len();
    }
    let result = crate::pv::call(crate::pv::OP_NET_HTTPS, request.as_ptr() as u64, out.as_mut_ptr() as u64, out.len() as u64, 0);
    if result < 0 {
        return Err("https fetch failed");
    }
    Ok(((result >> 32) as u16, (result & 0xFFFF_FFFF) as usize))
}

/// Plain-HTTP GET. Writes the response body to `out` and returns (status, body length).
/// Follows up to four redirects; a redirect to https fails honestly because there is no TLS.
pub unsafe fn get(host: &str, path: &str, out: &mut [u8]) -> Result<(u16, usize), &'static str> {
    if host.len() > 95 || path.len() > 191 {
        return Err("url too long");
    }
    let mut host_buf = [0u8; 96];
    let mut path_buf = [0u8; 192];
    let hl = host.len().min(95);
    host_buf[..hl].copy_from_slice(&host.as_bytes()[..hl]);
    let pl = path.len().min(191);
    path_buf[..pl].copy_from_slice(&path.as_bytes()[..pl]);
    let (mut host_len, mut path_len) = (hl, pl);
    for _ in 0..5 {
        let h = core::str::from_utf8(&host_buf[..host_len]).map_err(|_| "bad host")?;
        let p = core::str::from_utf8(&path_buf[..path_len]).map_err(|_| "bad path")?;
        let (status, body) = get_once(h, p, out)?;
        if !(301..=304).contains(&status) && status != 307 && status != 308 {
            return Ok((status, body));
        }
        let location = core::slice::from_raw_parts((&raw const LOCATION) as *const u8, LOCATION_LEN);
        let location = match core::str::from_utf8(location) {
            Ok(location) if !location.is_empty() => location,
            _ => return Ok((status, body)),
        };
        if let Some(rest) = location.strip_prefix("https://") {
            let (host, path) = match rest.find('/') {
                Some(at) => (&rest[..at], &rest[at..]),
                None => (rest, "/"),
            };
            return get_https(host, path, out);
        }
        // location borrows the static, so copy it before the next request overwrites it
        let mut copy = [0u8; 256];
        let cl = location.len().min(255);
        copy[..cl].copy_from_slice(&location.as_bytes()[..cl]);
        let location = core::str::from_utf8(&copy[..cl]).map_err(|_| "bad redirect")?;
        if location.starts_with("//") {
            // protocol-relative: //host/path - parse as host+path below
            let trimmed = &location[2..];
            let (h2, p2) = match trimmed.find('/') {
                Some(at) => (&trimmed[..at], &trimmed[at..]),
                None => (trimmed, "/"),
            };
            let n = h2.len().min(95);
            host_buf[..n].copy_from_slice(h2.as_bytes());
            host_len = n;
            let m = p2.len().min(191);
            path_buf[..m].copy_from_slice(p2.as_bytes());
            path_len = m;
        } else if location.starts_with('/') {
            // same host, absolute path
            let m = location.len().min(191);
            path_buf[..m].copy_from_slice(location.as_bytes());
            path_len = m;
        } else {
            // absolute http URL or a bare relative path
            let stripped = location.strip_prefix("http://").unwrap_or(location);
            if location.starts_with("http") {
                let (h2, p2) = match stripped.find('/') {
                    Some(at) => (&stripped[..at], &stripped[at..]),
                    None => (stripped, "/"),
                };
                let n = h2.len().min(95);
                host_buf[..n].copy_from_slice(h2.as_bytes());
                host_len = n;
                let m = p2.len().min(191);
                path_buf[..m].copy_from_slice(p2.as_bytes());
                path_len = m;
            } else {
                // bare relative redirect: treat as a root path on the same host
                path_buf[0] = b'/';
                let m = stripped.len().min(190);
                path_buf[1..1 + m].copy_from_slice(&stripped.as_bytes()[..m]);
                path_len = m + 1;
            }
        }
    }
    Err("too many redirects")
}

static mut LOCATION: [u8; 256] = [0; 256];
static mut LOCATION_LEN: usize = 0;

/// Splits "name:port" into its parts; the port defaults to 80.
fn split_port(host: &str) -> (&str, u16) {
    match host.rsplit_once(':') {
        Some((name, port)) if !name.is_empty() => match port.parse::<u16>() {
            Ok(port) => (name, port),
            Err(_) => (host, 80),
        },
        _ => (host, 80),
    }
}

unsafe fn get_once(host: &str, path: &str, out: &mut [u8]) -> Result<(u16, usize), &'static str> {
    LOCATION_LEN = 0;
    if HOST {
        return get_host(host, path, out);
    }
    let (name, port) = split_port(host);
    let stack = match (*(&raw mut STACK)).as_mut() {
        Some(stack) if stack.configured => stack,
        _ => return Err("network is down"),
    };
    let deadline = stack.now().total_millis() + 60_000;

    let handle = {
        let cx = stack.iface.context();
        stack
            .sockets
            .get_mut::<dns::Socket>(stack.dns)
            .start_query(cx, name, DnsQueryType::A)
            .map_err(|_| "dns query could not start")?
    };
    let remote = loop {
        if stack.now().total_millis() > deadline {
            return Err("dns timeout");
        }
        stack.poll();
        match stack.sockets.get_mut::<dns::Socket>(stack.dns).get_query_result(handle) {
            Ok(addrs) => match addrs.first() {
                Some(IpAddress::Ipv4(ip)) => break *ip,
                _ => return Err("dns returned no address"),
            },
            Err(dns::GetQueryResultError::Pending) => {}
            Err(_) => return Err("dns failed"),
        }
    };

    stack.port = if stack.port >= 65000 { 49152 } else { stack.port + 1 };
    {
        let cx = stack.iface.context();
        let socket = stack.sockets.get_mut::<tcp::Socket>(stack.tcp);
        socket.abort();
        socket.connect(cx, (IpAddress::Ipv4(remote), port), stack.port).map_err(|_| "tcp connect failed")?;
    }

    let mut sent = false;
    let mut length = 0usize;
    loop {
        if stack.now().total_millis() > deadline {
            return Err("http timeout");
        }
        stack.poll();
        let socket = stack.sockets.get_mut::<tcp::Socket>(stack.tcp);
        if socket.may_send() && !sent {
            for part in [&b"GET "[..], path.as_bytes(), &b" HTTP/1.0\r\nHost: "[..], host.as_bytes(), &b"\r\nUser-Agent: tinyos\r\nConnection: close\r\n\r\n"[..]] {
                let _ = socket.send_slice(part);
            }
            sent = true;
        }
        while socket.can_recv() {
            let space = out.len() - length;
            if space == 0 {
                // Truncated pages still render - stop reading rather than failing outright.
                socket.abort();
                return parse_response(out, length);
            }
            let taken = socket
                .recv(|data| {
                    let n = data.len().min(space);
                    out[length..length + n].copy_from_slice(&data[..n]);
                    (n, n)
                })
                .unwrap_or(0);
            length += taken;
            if taken == 0 {
                break;
            }
        }
        if sent && !socket.may_recv() && !socket.can_recv() {
            break;
        }
        if !socket.is_active() && !sent {
            return Err("connection refused");
        }
    }
    stack.sockets.get_mut::<tcp::Socket>(stack.tcp).abort();

    parse_response(out, length)
}

fn parse_response(out: &mut [u8], length: usize) -> Result<(u16, usize), &'static str> {
    let response = &out[..length];
    let header_end = response.windows(4).position(|w| w == b"\r\n\r\n").ok_or("malformed response")? + 4;
    let status = {
        let line = &response[..response.iter().position(|b| *b == b'\r').unwrap_or(0)];
        let mut parts = line.split(|b| *b == b' ');
        parts.next();
        parts.next().and_then(|code| core::str::from_utf8(code).ok()).and_then(|code| code.parse().ok()).unwrap_or(0)
    };
    // Extract the Location header (case-insensitive) for redirect following.
    unsafe {
        LOCATION_LEN = 0;
        let headers = &response[..header_end];
        let mut at = 0;
        while at < headers.len() {
            let end = headers[at..].iter().position(|b| *b == b'\n').map(|p| at + p + 1).unwrap_or(headers.len());
            let line = &headers[at..end];
            at = end;
            if line.len() > 9 && line[..8].eq_ignore_ascii_case(b"location") {
                if let Some(colon) = line.iter().position(|b| *b == b':') {
                    let value = &line[colon + 1..];
                    let value = core::str::from_utf8(value).unwrap_or("").trim();
                    let n = value.len().min(255);
                    (&raw mut LOCATION as *mut u8).copy_from_nonoverlapping(value.as_ptr(), n);
                    LOCATION_LEN = n;
                }
                break;
            }
        }
    }
    let body = length - header_end;
    unsafe { RECEIVED += length as u64 };
    out.copy_within(header_end..length, 0);
    Ok((status, body))
}

static mut HOST: bool = false;
static mut RECEIVED: u64 = 0;

pub fn received() -> u64 {
    unsafe { RECEIVED }
}

/// Uses the emulator's host sockets instead of a NIC (paravirtual path).
pub unsafe fn init_host() {
    HOST = true;
    serial::write_str("net: host sockets via emulator\n");
}

pub fn is_host() -> bool {
    unsafe { HOST }
}

unsafe fn get_host(host: &str, path: &str, out: &mut [u8]) -> Result<(u16, usize), &'static str> {
    use crate::pv;
    let (name, port) = split_port(host);
    let address = pv::call(pv::OP_NET_RESOLVE, name.as_ptr() as u64, name.len() as u64, 0, 0);
    if address < 0 {
        return Err("dns failed");
    }
    let handle = pv::call(pv::OP_NET_CONNECT, address as u64, port as u64, 0, 0);
    if handle < 0 {
        return Err("tcp connect failed");
    }
    let mut request = [0u8; 384];
    let mut length = 0usize;
    for part in [&b"GET "[..], path.as_bytes(), &b" HTTP/1.0\r\nHost: "[..], host.as_bytes(), &b"\r\nUser-Agent: tinyos\r\nConnection: close\r\n\r\n"[..]] {
        if length + part.len() > request.len() {
            pv::call(pv::OP_NET_CLOSE, handle as u64, 0, 0, 0);
            return Err("request too long");
        }
        request[length..length + part.len()].copy_from_slice(part);
        length += part.len();
    }
    if pv::call(pv::OP_NET_SEND, handle as u64, request.as_ptr() as u64, length as u64, 0) < 0 {
        pv::call(pv::OP_NET_CLOSE, handle as u64, 0, 0, 0);
        return Err("send failed");
    }
    let mut received = 0usize;
    let mut idle = 0u32;
    loop {
        if received == out.len() {
            // Truncated pages still render - stop reading rather than failing outright.
            pv::call(pv::OP_NET_CLOSE, handle as u64, 0, 0, 0);
            return parse_response(out, received);
        }
        let count = pv::call(pv::OP_NET_RECV, handle as u64, out.as_mut_ptr().add(received) as u64, (out.len() - received) as u64, 0);
        if count > 0 {
            received += count as usize;
            idle = 0;
        } else if count == 0 {
            idle += 1;
            if idle > 1200 {
                pv::call(pv::OP_NET_CLOSE, handle as u64, 0, 0, 0);
                return Err("http timeout");
            }
        } else {
            break;
        }
    }
    pv::call(pv::OP_NET_CLOSE, handle as u64, 0, 0, 0);
    parse_response(out, received)
}