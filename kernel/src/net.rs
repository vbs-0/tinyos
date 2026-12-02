//! smoltcp-backed network stack over virtio-net: DHCP, DNS, and a plain-HTTP fetch.

use core::arch::x86_64::_rdtsc;

use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet, SocketStorage};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::{dhcpv4, dns, tcp};
use smoltcp::time::Instant;
use smoltcp::wire::{DnsQueryType, EthernetAddress, HardwareAddress, IpAddress, IpCidr, Ipv4Address};

use crate::serial;
use crate::virtio_net;

const TSC_PER_MS: u64 = 2_000_000;

fn now(start: u64) -> Instant {
    Instant::from_millis(((unsafe { _rdtsc() } - start) / TSC_PER_MS) as i64)
}

struct Nic;
struct Rx(([u8; 1536], usize));
struct Tx;

impl RxToken for Rx {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0.0[..self.0.1])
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
        let mut frame = ([0u8; 1536], 0usize);
        let got = unsafe {
            virtio_net::receive(|data| {
                let n = data.len().min(1536);
                frame.0[..n].copy_from_slice(&data[..n]);
                frame.1 = n;
            })
        };
        if got && frame.1 > 0 { Some((Rx(frame), Tx)) } else { None }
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

static mut TCP_RX: [u8; 16384] = [0; 16384];
static mut TCP_TX: [u8; 2048] = [0; 2048];

fn print_ip(octets: [u8; 4]) {
    for (i, o) in octets.iter().enumerate() {
        serial::write_dec(*o as u64);
        serial::write_str(if i < 3 { "." } else { "" });
    }
}

/// Brings the link up via DHCP, resolves `host`, and fetches `path` over HTTP/1.0.
/// Prints the status line. Returns true when a status line was received.
pub unsafe fn http_probe(host: &str, path: &str) -> bool {
    if !virtio_net::ready() {
        return false;
    }
    let start = _rdtsc();
    let mut nic = Nic;
    let mac = virtio_net::MAC;
    let mut iface = Interface::new(
        Config::new(HardwareAddress::Ethernet(EthernetAddress(mac))),
        &mut nic,
        now(start),
    );

    let mut storage = [SocketStorage::EMPTY; 4];
    let mut sockets = SocketSet::new(&mut storage[..]);
    let dhcp = sockets.add(dhcpv4::Socket::new());
    let mut dns_queries = [None; 1];
    let dns_handle = sockets.add(dns::Socket::new(&[], &mut dns_queries[..]));
    let tcp_handle = sockets.add(tcp::Socket::new(
        tcp::SocketBuffer::new(core::slice::from_raw_parts_mut((&raw mut TCP_RX) as *mut u8, 16384)),
        tcp::SocketBuffer::new(core::slice::from_raw_parts_mut((&raw mut TCP_TX) as *mut u8, 2048)),
    ));

    let mut configured = false;
    let mut query = None;
    let mut remote = None;
    let mut sent = false;
    let mut status = [0u8; 64];
    let mut status_len = 0usize;
    let mut connecting = false;

    loop {
        let t = now(start);
        if t.total_millis() > 15_000 {
            serial::write_str("net: timeout\n");
            return false;
        }
        iface.poll(t, &mut nic, &mut sockets);

        let lease = match sockets.get_mut::<dhcpv4::Socket>(dhcp).poll() {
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
            iface.update_ip_addrs(|addrs| {
                addrs.clear();
                let _ = addrs.push(IpCidr::Ipv4(address));
            });
            if let Some(router) = router {
                let _ = iface.routes_mut().add_default_ipv4_route(router);
            }
            sockets.get_mut::<dns::Socket>(dns_handle).update_servers(&servers[..count]);
            serial::write_str("net: dhcp configured ");
            print_ip(address.address().octets());
            serial::write_str("\n");
            configured = true;
        }

        if configured && query.is_none() && remote.is_none() {
            let cx = iface.context();
            query = sockets.get_mut::<dns::Socket>(dns_handle).start_query(cx, host, DnsQueryType::A).ok();
            if query.is_none() {
                serial::write_str("net: dns query failed to start\n");
                return false;
            }
        }
        if let Some(handle) = query {
            match sockets.get_mut::<dns::Socket>(dns_handle).get_query_result(handle) {
                Ok(addrs) => {
                    if let Some(IpAddress::Ipv4(ip)) = addrs.first() {
                        serial::write_str("net: dns ");
                        serial::write_str(host);
                        serial::write_str(" = ");
                        print_ip(ip.octets());
                        serial::write_str("\n");
                        remote = Some(*ip);
                    }
                    query = None;
                }
                Err(dns::GetQueryResultError::Pending) => {}
                Err(_) => {
                    serial::write_str("net: dns failed\n");
                    return false;
                }
            }
        }

        if let Some(ip) = remote {
            if !connecting {
                let cx = iface.context();
                let socket = sockets.get_mut::<tcp::Socket>(tcp_handle);
                if socket.connect(cx, (IpAddress::Ipv4(ip), 80), 49152).is_err() {
                    serial::write_str("net: tcp connect failed\n");
                    return false;
                }
                connecting = true;
            }
            let socket = sockets.get_mut::<tcp::Socket>(tcp_handle);
            if socket.may_send() && !sent {
                let _ = socket.send_slice(b"GET ");
                let _ = socket.send_slice(path.as_bytes());
                let _ = socket.send_slice(b" HTTP/1.0\r\nHost: ");
                let _ = socket.send_slice(host.as_bytes());
                let _ = socket.send_slice(b"\r\nConnection: close\r\n\r\n");
                sent = true;
            }
            if socket.can_recv() {
                let _ = socket.recv(|data| {
                    let mut i = 0;
                    while i < data.len() && status_len < status.len() {
                        status[status_len] = data[i];
                        status_len += 1;
                        i += 1;
                    }
                    (data.len(), ())
                });
                if status[..status_len].contains(&b'\n') {
                    let line_end = status[..status_len].iter().position(|b| *b == b'\r' || *b == b'\n').unwrap_or(status_len);
                    serial::write_str("net: http ");
                    serial::write_str(core::str::from_utf8(&status[..line_end]).unwrap_or("?"));
                    serial::write_str("\n");
                    socket.abort();
                    return true;
                }
            }
            if sent && !socket.is_active() && status_len == 0 {
                serial::write_str("net: connection closed without response\n");
                return false;
            }
        }
    }
}



