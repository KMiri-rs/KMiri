//! KMiri interrupt shims shared by the IRQ regression tests.

#![allow(dead_code)]

/// What the interrupt entry is called for, its first argument (`kind`). The
/// second is the number of the line for `LINE`, and 0 otherwise.
pub const TIMER: u32 = 0;
pub const IPI: u32 = 1;
pub const LINE: u32 = 2;

unsafe extern "Rust" {
    fn kern_miri_irq_is_enabled() -> bool;
    fn kern_miri_irq_disable();
    fn kern_miri_irq_enable();
    fn kern_miri_register_irq_entry(entry: fn(u32, u32));
    fn kern_miri_wait_for_interrupt(enable_irq: bool);
    fn kern_miri_current_cpu() -> usize;
    fn kern_miri_ipi_send(cpu: usize);
    fn kern_miri_time_now() -> u64;
    fn kern_miri_timer_set(deadline: u64);
    fn kern_miri_irq_line_set_target(line: u32, cpu: usize);
    fn kern_miri_irq_line_set_masked(line: u32, masked: bool);
    fn kern_miri_irq_line_ack(line: u32);
}

pub struct IrqGuard {
    was_enabled: bool,
}

impl IrqGuard {
    pub fn new() -> Self {
        let was_enabled = is_enabled();
        disable();
        Self { was_enabled }
    }
}

impl Drop for IrqGuard {
    fn drop(&mut self) {
        if self.was_enabled {
            enable();
        }
    }
}

/// Registers the entry. Every CPU starts with interrupts off: a test that
/// takes them turns them on (`enable`, `start_timer`, `halt`).
pub fn register_entry(entry: fn(u32, u32)) {
    unsafe { kern_miri_register_irq_entry(entry) };
}

pub fn is_enabled() -> bool {
    unsafe { kern_miri_irq_is_enabled() }
}

pub fn enable() {
    unsafe { kern_miri_irq_enable() };
}

pub fn disable() {
    unsafe { kern_miri_irq_disable() };
}

/// Sends CPU `cpu` an IPI.
pub fn send_ipi(cpu: usize) {
    unsafe { kern_miri_ipi_send(cpu) };
}

/// Interrupts this CPU: an IPI to itself, which with interrupts on arrives
/// before the next statement.
pub fn raise() {
    unsafe { kern_miri_ipi_send(kern_miri_current_cpu()) };
}

/// The time since the machine started, in nanoseconds.
pub fn now() -> u64 {
    unsafe { kern_miri_time_now() }
}

/// The timer of this CPU expires at `deadline`.
pub fn set_timer(deadline: u64) {
    unsafe { kern_miri_timer_set(deadline) };
}

pub fn stop_timer() {
    set_timer(u64::MAX);
}

/// The time between two ticks, more basic blocks than a test runs: only the
/// injection counters of `[irq]`, or halting, get to one.
pub const TICK: u64 = 1_000_000_000;

/// Sets the timer a tick ahead. The timer is a level, so the handler of a tick
/// calls this too, or the interrupt comes back as soon as interrupts are on.
pub fn next_tick() {
    set_timer(now() + TICK);
}

/// Starts the ticks of this CPU and turns its interrupts on. Each time an
/// injection counter of `[irq]` fires, time moves on to the next tick.
pub fn start_timer() {
    next_tick();
    enable();
}

/// Stops this CPU until an interrupt is pending, leaving the flag as it is.
pub fn wait() {
    unsafe { kern_miri_wait_for_interrupt(false) }
}

/// Turns interrupts on and stops this CPU until one comes, in one step.
pub fn halt() {
    unsafe { kern_miri_wait_for_interrupt(true) }
}

pub fn set_line_target(line: u32, cpu: usize) {
    unsafe { kern_miri_irq_line_set_target(line, cpu) };
}

pub fn mask_line(line: u32) {
    unsafe { kern_miri_irq_line_set_masked(line, true) };
}

pub fn unmask_line(line: u32) {
    unsafe { kern_miri_irq_line_set_masked(line, false) };
}

pub fn ack_line(line: u32) {
    unsafe { kern_miri_irq_line_ack(line) };
}
