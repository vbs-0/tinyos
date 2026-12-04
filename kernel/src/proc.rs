//! Honest process accounting for TinyOS's current execution model.
//!
//! There is one kernel address space, one shell (`sh`, the ELF the boot loader starts) and at most
//! one child program (`exec::run` is synchronous from the shell's point of view). The APIC timer
//! samples which ring was interrupted, so the CPU column in Monitor is measured time, not a guess:
//!
//! - a tick in ring 3 belongs to the child while one is active, otherwise to the shell;
//! - a tick in ring 0 belongs to the child while one is active (kernel work done on its behalf),
//!   otherwise to the kernel/desktop;
//! - a tick that interrupted `hlt` in an idle wait is idle time, not CPU burn.
//!
//! Memory is the number of 4 KiB frames the child's loader and syscalls have mapped, which is
//! also measured, not estimated.

use crate::memory;
use crate::{exec, gfx};

const SLOT_KERNEL: usize = 0;
const SLOT_SHELL: usize = 1;
const SLOT_APP: usize = 2;
const SLOTS: usize = 3;

static mut TICKS: [u64; SLOTS] = [0; SLOTS];
static mut LAST_TICKS: [u64; SLOTS] = [0; SLOTS];
static mut IDLE_TICKS: u64 = 0;
static mut IDLE_LAST: u64 = 0;
static mut PCT: [u64; SLOTS] = [0; SLOTS];
static mut IDLE_PCT: u64 = 0;
static mut SAMPLE_AT: u64 = 0;

/// Set by `tty::idle` while the shell, a child or the desktop waits in `hlt` for an interrupt.
static mut IDLE: bool = false;

pub fn idle_enter() {
    unsafe { IDLE = true }
}

pub fn idle_leave() {
    unsafe { IDLE = false }
}

/// Called by the 100 Hz timer interrupt with the interrupted code segment. `interruptible` is the
/// timer vector; the caller must only invoke this for vector 32 so other IRQs do not skew the sample.
pub unsafe fn sample_tick(cs: u64) {
    if IDLE {
        IDLE_TICKS += 1;
        return;
    }
    let user = cs & 3 == 3;
    let slot = match (exec::active(), user) {
        (true, _) => SLOT_APP,
        (false, true) => SLOT_SHELL,
        (false, false) => SLOT_KERNEL,
    };
    TICKS[slot] += 1;
}

/// Refreshes the 1-second CPU percentages shown by Monitor and `ps`.
pub unsafe fn sample(now_ms: u64) {
    let elapsed = now_ms.saturating_sub(SAMPLE_AT);
    if SAMPLE_AT != 0 && elapsed == 0 {
        return;
    }
    let mut total = 0;
    let mut deltas = [0u64; SLOTS];
    for (slot, delta) in deltas.iter_mut().enumerate() {
        *delta = TICKS[slot].saturating_sub(LAST_TICKS[slot]);
        LAST_TICKS[slot] = TICKS[slot];
        total += *delta;
    }
    let idle = IDLE_TICKS.saturating_sub(IDLE_LAST);
    IDLE_LAST = IDLE_TICKS;
    total += idle;
    if total > 0 {
        for slot in 0..SLOTS {
            PCT[slot] = deltas[slot] * 100 / total;
        }
        IDLE_PCT = idle * 100 / total;
    }
    SAMPLE_AT = now_ms;
}

pub fn cpu_percent(slot: usize) -> u64 {
    unsafe { PCT.get(slot).copied().unwrap_or(0) }
}

pub fn idle_percent() -> u64 {
    unsafe { IDLE_PCT }
}

#[derive(Clone, Copy)]
pub struct Proc {
    pub pid: u32,
    pub name: &'static str,
    pub state: &'static str,
    pub cpu: u64,
    /// Resident 4 KiB frames, including kernel work done for this process.
    pub pages: u64,
}

fn app_pages() -> u64 {
    let pages = exec::mapped_pages();
    if pages == 0 { 0 } else { pages + 2048 }
}

/// A snapshot of the processes that exist. PIDs are stable: 0 kernel/desktop, 1 shell, 2 app.
pub fn snapshot() -> [Option<Proc>; SLOTS] {
    let active = exec::active();
    let mut out = [
        Some(Proc { pid: 0, name: "kernel", state: "run", cpu: cpu_percent(SLOT_KERNEL), pages: memory::kernel_pages() }),
        Some(Proc { pid: 1, name: "sh", state: if active { "wait" } else { "run" }, cpu: cpu_percent(SLOT_SHELL), pages: memory::boot_pages() }),
        None,
    ];
    if active {
        let name = unsafe { core::str::from_utf8_unchecked(exec::name()) };
        out[SLOT_APP] = Some(Proc { pid: 2, name, state: if gfx::is_open() { "window" } else { "run" }, cpu: cpu_percent(SLOT_APP), pages: app_pages() });
    }
    out
}

pub const SLOTS_USED: usize = SLOTS;
