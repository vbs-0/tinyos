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

/// Plain-HTTP GET. Writes the response body to `out` and returns (status, body length).
pub unsafe fn get(host: &str, path: &str, out: &mut [u8]) -> Result<(u16, usize), &'static str> {
    if HOST {
        return get_host(host, path, out);
    }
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
            .start_query(cx, host, DnsQueryType::A)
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
        socket.connect(cx, (IpAddress::Ipv4(remote), 80), stack.port).map_err(|_| "tcp connect failed")?;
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
                socket.abort();
                return Err("response larger than buffer");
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
    let address = pv::call(pv::OP_NET_RESOLVE, host.as_ptr() as u64, host.len() as u64, 0, 0);
    if address < 0 {
        return Err("dns failed");
    }
    let handle = pv::call(pv::OP_NET_CONNECT, address as u64, 80, 0, 0);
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
            pv::call(pv::OP_NET_CLOSE, handle as u64, 0, 0, 0);
            return Err("response larger than buffer");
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