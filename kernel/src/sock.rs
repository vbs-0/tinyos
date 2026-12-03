//! BSD socket layer for Linux programs, built on the paravirtual TCP and DNS operations.
//!
//! TCP sockets map onto emulator streams. UDP sockets exist for the resolver: a datagram
//! sent to port 53 is answered locally from the host's DNS, so musl's getaddrinfo works
//! unchanged. Socket descriptors are numbered from 100 so they never collide with files.

use crate::pv;
use crate::serial;

const MAX: usize = 8;
const FD_BASE: u64 = 100;
const RX: usize = 32 * 1024;
const TX: usize = 16 * 1024;
const QUEUE: usize = 4;
const DGRAM: usize = 512;

#[derive(Clone, Copy)]
struct Sock {
    used: bool,
    stream: bool,
    nonblock: bool,
    eof: bool,
    handle: i64,
    rx_len: usize,
    rx_pos: usize,
    peer: [u8; 16],
    event: bool,
    counter: u64,
    queued: usize,
    qlen: [usize; QUEUE],
}

const NONE: Sock = Sock { used: false, stream: false, nonblock: false, eof: false, handle: -1, rx_len: 0, rx_pos: 0, peer: [0; 16], event: false, counter: 0, queued: 0, qlen: [0; QUEUE] };

static mut SOCKS: [Sock; MAX] = [NONE; MAX];
static mut RXBUF: [[u8; RX]; MAX] = [[0; RX]; MAX];
static mut TXBUF: [u8; TX] = [0; TX];
static mut DG: [[[u8; DGRAM]; QUEUE]; MAX] = [[[0; DGRAM]; QUEUE]; MAX];

pub fn is_sock(fd: u64) -> bool {
    fd >= FD_BASE && fd < FD_BASE + MAX as u64
}

unsafe fn slot_of(fd: u64) -> Option<usize> {
    if is_sock(fd) && SOCKS[(fd - FD_BASE) as usize].used {
        Some((fd - FD_BASE) as usize)
    } else {
        None
    }
}

pub unsafe fn socket(domain: u64, ty: u64) -> i64 {
    if domain != 2 {
        return -97;
    }
    let kind = ty & 0xF;
    if kind != 1 && kind != 2 {
        return -94;
    }
    for slot in 0..MAX {
        if !SOCKS[slot].used {
            SOCKS[slot] = Sock { used: true, stream: kind == 1, nonblock: ty & 0x800 != 0, ..NONE };
            return (FD_BASE + slot as u64) as i64;
        }
    }
    -24
}

/// eventfd(2): a counter descriptor. A write adds to it and a read returns it and resets it to
/// zero; a read of zero reports EAGAIN, since nothing else could ever make it non-zero while the
/// reader waits.
pub unsafe fn eventfd(initial: u64, flags: u64) -> i64 {
    for slot in 0..MAX {
        if !SOCKS[slot].used {
            SOCKS[slot] = Sock { used: true, stream: true, nonblock: flags & 0x800 != 0, event: true, counter: initial, ..NONE };
            return (FD_BASE + slot as u64) as i64;
        }
    }
    -24
}

pub unsafe fn connect(fd: u64, addr: *const u8, len: u64) -> i64 {
    let Some(slot) = slot_of(fd) else { return -9 };
    if len < 8 {
        return -22;
    }
    let mut peer = [0u8; 16];
    core::ptr::copy_nonoverlapping(addr, peer.as_mut_ptr(), (len as usize).min(16));
    SOCKS[slot].peer = peer;
    if !SOCKS[slot].stream {
        return 0;
    }
    let ip = u32::from_be_bytes([peer[4], peer[5], peer[6], peer[7]]);
    let port = u16::from_be_bytes([peer[2], peer[3]]);
    let handle = pv::call(pv::OP_NET_CONNECT, ip as u64, port as u64, 0, 0);
    serial::write_str("sock: connect port ");
    serial::write_dec(port as u64);
    serial::write_str(" => ");
    serial::write_dec(handle as u64);
    serial::write_str("\n");
    if handle < 0 {
        return -111;
    }
    SOCKS[slot].handle = handle;
    0
}

unsafe fn dns(slot: usize, query: &[u8], peer: [u8; 16]) {
    if query.len() < 17 || SOCKS[slot].queued >= QUEUE {
        return;
    }
    let mut name = [0u8; 256];
    let (mut used, mut at) = (0usize, 12usize);
    while at < query.len() && query[at] != 0 {
        let label = query[at] as usize;
        if at + 1 + label > query.len() || used + label + 1 > 255 {
            return;
        }
        if used > 0 {
            name[used] = b'.';
            used += 1;
        }
        name[used..used + label].copy_from_slice(&query[at + 1..at + 1 + label]);
        used += label;
        at += 1 + label;
    }
    let question_end = at + 5;
    if question_end > query.len() || question_end + 16 > DGRAM {
        return;
    }
    let qtype = u16::from_be_bytes([query[at + 1], query[at + 2]]);
    let ip = if qtype == 1 { pv::call(pv::OP_NET_RESOLVE, name.as_ptr() as u64, used as u64, 0, 0) } else { -1 };
    let found = ip >= 0;
    let index = SOCKS[slot].queued;
    let reply = &mut DG[slot][index];
    reply[..question_end].copy_from_slice(&query[..question_end]);
    reply[2] = 0x81;
    reply[3] = 0x80 | if qtype == 1 && !found { 3 } else { 0 };
    reply[4..12].copy_from_slice(&[0, 1, 0, found as u8, 0, 0, 0, 0]);
    let mut length = question_end;
    if found {
        let octets = (ip as u32).to_be_bytes();
        let answer = [0xC0, 0x0C, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, octets[0], octets[1], octets[2], octets[3]];
        reply[length..length + 16].copy_from_slice(&answer);
        length += 16;
    }
    SOCKS[slot].qlen[index] = length;
    SOCKS[slot].queued += 1;
    SOCKS[slot].peer = peer;
    serial::write_str("sock: dns ");
    serial::write_str(core::str::from_utf8(&name[..used]).unwrap_or("?"));
    serial::write_str(if found { " found\n" } else { " none\n" });
}

pub unsafe fn sendto(fd: u64, buf: *const u8, len: usize, dest: *const u8, dest_len: u64) -> i64 {
    let Some(slot) = slot_of(fd) else { return -9 };
    if SOCKS[slot].event {
        if len < 8 {
            return -22;
        }
        SOCKS[slot].counter = SOCKS[slot].counter.saturating_add(core::ptr::read_unaligned(buf as *const u64));
        return 8;
    }
    if SOCKS[slot].stream {
        if SOCKS[slot].handle < 0 {
            return -107;
        }
        let mut sent = 0usize;
        while sent < len {
            let chunk = (len - sent).min(TX);
            core::ptr::copy_nonoverlapping(buf.add(sent), (&raw mut TXBUF) as *mut u8, chunk);
            if pv::call(pv::OP_NET_SEND, SOCKS[slot].handle as u64, (&raw const TXBUF) as u64, chunk as u64, 0) < 0 {
                return -32;
            }
            sent += chunk;
        }
        return len as i64;
    }
    let mut peer = SOCKS[slot].peer;
    if !dest.is_null() && dest_len >= 8 {
        core::ptr::copy_nonoverlapping(dest, peer.as_mut_ptr(), (dest_len as usize).min(16));
    }
    if u16::from_be_bytes([peer[2], peer[3]]) == 53 {
        let query = core::slice::from_raw_parts(buf, len.min(DGRAM));
        dns(slot, query, peer);
        return len as i64;
    }
    -101
}

unsafe fn fill(slot: usize) {
    let sock = &mut SOCKS[slot];
    if !sock.stream || sock.rx_pos < sock.rx_len || sock.eof || sock.handle < 0 {
        return;
    }
    let got = pv::call(pv::OP_NET_RECV, sock.handle as u64, (&raw mut RXBUF[slot]) as u64, RX as u64, 0);
    if got > 0 {
        sock.rx_len = got as usize;
        sock.rx_pos = 0;
    } else if got < 0 {
        sock.eof = true;
    }
}

unsafe fn readable(slot: usize) -> bool {
    if SOCKS[slot].event {
        return SOCKS[slot].counter > 0;
    }
    fill(slot);
    let sock = &SOCKS[slot];
    if sock.stream { sock.rx_pos < sock.rx_len || sock.eof } else { sock.queued > 0 }
}

pub unsafe fn recvfrom(fd: u64, buf: *mut u8, len: usize, src: *mut u8, src_len: *mut u32) -> i64 {
    let Some(slot) = slot_of(fd) else { return -9 };
    if SOCKS[slot].event {
        if len < 8 {
            return -22;
        }
        if SOCKS[slot].counter == 0 {
            return -11;
        }
        core::ptr::write_unaligned(buf as *mut u64, SOCKS[slot].counter);
        SOCKS[slot].counter = 0;
        return 8;
    }
    if !SOCKS[slot].stream {
        if SOCKS[slot].queued == 0 {
            return -11;
        }
        let count = SOCKS[slot].qlen[0].min(len);
        core::ptr::copy_nonoverlapping(DG[slot][0].as_ptr(), buf, count);
        if !src.is_null() {
            core::ptr::copy_nonoverlapping(SOCKS[slot].peer.as_ptr(), src, 16);
            if !src_len.is_null() {
                *src_len = 16;
            }
        }
        for i in 1..SOCKS[slot].queued {
            DG[slot][i - 1] = DG[slot][i];
            SOCKS[slot].qlen[i - 1] = SOCKS[slot].qlen[i];
        }
        SOCKS[slot].queued -= 1;
        return count as i64;
    }
    if SOCKS[slot].handle < 0 {
        return -107;
    }
    let mut idle = 0u32;
    loop {
        fill(slot);
        let sock = &mut SOCKS[slot];
        if sock.rx_pos < sock.rx_len {
            let count = len.min(sock.rx_len - sock.rx_pos);
            core::ptr::copy_nonoverlapping(RXBUF[slot].as_ptr().add(sock.rx_pos), buf, count);
            sock.rx_pos += count;
            return count as i64;
        }
        if sock.eof {
            return 0;
        }
        if sock.nonblock {
            return -11;
        }
        crate::desktop::tick(true);
        idle += 1;
        if idle > 1200 {
            return 0;
        }
    }
}

pub unsafe fn close(fd: u64) -> i64 {
    let Some(slot) = slot_of(fd) else { return -9 };
    if SOCKS[slot].handle >= 0 {
        pv::call(pv::OP_NET_CLOSE, SOCKS[slot].handle as u64, 0, 0, 0);
    }
    SOCKS[slot] = NONE;
    0
}

pub unsafe fn fcntl(fd: u64, cmd: u64, arg: u64) -> i64 {
    let Some(slot) = slot_of(fd) else { return -9 };
    match cmd {
        3 => if SOCKS[slot].nonblock { 0x802 } else { 2 },
        4 => {
            SOCKS[slot].nonblock = arg & 0x800 != 0;
            0
        }
        _ => 0,
    }
}

pub unsafe fn ioctl(fd: u64, request: u64, arg: u64) -> i64 {
    let Some(slot) = slot_of(fd) else { return -9 };
    match request {
        0x5421 => {
            SOCKS[slot].nonblock = core::ptr::read_unaligned(arg as *const i32) != 0;
            0
        }
        0x541B => {
            fill(slot);
            core::ptr::write_unaligned(arg as *mut i32, (SOCKS[slot].rx_len - SOCKS[slot].rx_pos) as i32);
            0
        }
        _ => 0,
    }
}

unsafe fn expired(start: u64, timeout_ms: i64) -> bool {
    timeout_ms >= 0 && (crate::apic::ticks().wrapping_sub(start)) * 10 >= timeout_ms as u64
}

/// poll(2): sockets and terminals report real read readiness.
pub unsafe fn poll(fds: *mut u8, count: usize, timeout_ms: i64) -> i64 {
    let start = crate::apic::ticks();
    loop {
        let mut ready = 0i64;
        for i in 0..count {
            let entry = fds.add(i * 8);
            let fd = core::ptr::read_unaligned(entry as *const i32) as i64;
            let events = core::ptr::read_unaligned(entry.add(4) as *const i16);
            let mut revents = 0i16;
            if fd >= 0 && is_sock(fd as u64) {
                match slot_of(fd as u64) {
                    Some(slot) => {
                        if events & 1 != 0 && readable(slot) {
                            revents |= 1;
                        }
                        revents |= events & 4;
                    }
                    None => revents = 0x20,
                }
            } else if fd >= 0 && crate::tty::is_terminal(fd as u64) {
                if events & 1 != 0 && crate::tty::input_ready() {
                    revents |= 1;
                }
                revents |= events & 4;
            } else if fd >= 0 {
                revents = events & 5;
            }
            core::ptr::write_unaligned(entry.add(6) as *mut i16, revents);
            if revents != 0 {
                ready += 1;
            }
        }
        if ready > 0 || timeout_ms == 0 || expired(start, timeout_ms) {
            return ready;
        }
        crate::tty::idle();
        crate::desktop::tick(true);
    }
}

/// select(2) over up to 1024 descriptors.
pub unsafe fn select(count: usize, read: *mut u64, write: *mut u64, timeout_ms: i64) -> i64 {
    let words = count.div_ceil(64).min(16);
    let (mut want_read, mut want_write) = ([0u64; 16], [0u64; 16]);
    for w in 0..words {
        if !read.is_null() {
            want_read[w] = *read.add(w);
        }
        if !write.is_null() {
            want_write[w] = *write.add(w);
        }
    }
    let start = crate::apic::ticks();
    loop {
        let (mut got_read, mut got_write) = ([0u64; 16], [0u64; 16]);
        let mut ready = 0i64;
        for fd in 0..count.min(1024) {
            let (w, bit) = (fd / 64, 1u64 << (fd % 64));
            let wants_read = want_read[w] & bit != 0;
            let wants_write = want_write[w] & bit != 0;
            let socket = is_sock(fd as u64);
            let usable = if socket { slot_of(fd as u64) } else { None };
            if wants_read && if socket {
                usable.is_some_and(|slot| readable(slot))
            } else if crate::tty::is_terminal(fd as u64) {
                crate::tty::input_ready()
            } else {
                true
            } {
                got_read[w] |= bit;
                ready += 1;
            }
            if wants_write && (!socket || usable.is_some()) {
                got_write[w] |= bit;
                ready += 1;
            }
        }
        if ready > 0 || timeout_ms == 0 || expired(start, timeout_ms) {
            for w in 0..words {
                if !read.is_null() {
                    *read.add(w) = got_read[w];
                }
                if !write.is_null() {
                    *write.add(w) = got_write[w];
                }
            }
            return ready;
        }
        crate::tty::idle();
        crate::desktop::tick(true);
    }
}

/// sendmsg(2): iovec gather over sendto.
pub unsafe fn sendmsg(fd: u64, msg: *const u8) -> i64 {
    let name = *(msg as *const *const u8);
    let name_len = *(msg.add(8) as *const u32) as u64;
    let iov = *(msg.add(16) as *const *const u64);
    let iov_len = *(msg.add(24) as *const u64) as usize;
    let mut total = 0i64;
    for i in 0..iov_len {
        let base = *iov.add(i * 2) as *const u8;
        let len = *iov.add(i * 2 + 1) as usize;
        let sent = sendto(fd, base, len, name, name_len);
        if sent < 0 {
            return if total > 0 { total } else { sent };
        }
        total += sent;
    }
    total
}

/// recvmsg(2): iovec scatter over recvfrom; the source address goes to msg_name.
pub unsafe fn recvmsg(fd: u64, msg: *mut u8) -> i64 {
    let name = *(msg as *const *mut u8);
    let name_len = msg.add(8) as *mut u32;
    let iov = *(msg.add(16) as *const *const u64);
    let iov_len = *(msg.add(24) as *const u64) as usize;
    let mut total = 0i64;
    for i in 0..iov_len {
        let base = *iov.add(i * 2) as *mut u8;
        let len = *iov.add(i * 2 + 1) as usize;
        let (src, src_len) = if i == 0 { (name, name_len) } else { (core::ptr::null_mut(), core::ptr::null_mut()) };
        let got = recvfrom(fd, base, len, src, src_len);
        if got < 0 {
            return if total > 0 { total } else { got };
        }
        total += got;
        if (got as usize) < len {
            break;
        }
    }
    *(msg.add(48) as *mut u32) = 0;
    total
}
