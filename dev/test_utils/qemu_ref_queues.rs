//! What the `qemu-ref-*` tests that use virtqueues share besides
//! `qemu_ref.rs`: the counterpart of `dev/qemu-reference/common/guest_queues.h`.
//! The rings and the buffers are in a static handed to the device, on a
//! machine without page tables; places in it are given as offsets.

#![allow(dead_code)]

#[path = "qemu_ref.rs"]
mod qemu_ref;

pub use qemu_ref::*;

unsafe extern "Rust" {
    fn kern_miri_dma_map(daddr: usize, ptr: *mut u8, len: usize, direction: usize);
}

#[repr(align(0x1000))]
struct Memory([u8; 0x10000]);

static mut MEMORY: Memory = Memory([0; 0x10000]);

/// The direction of `kern_miri_dma_map` for memory the device reads and writes.
const BOTH: usize = 2;

/// The physical address of the place `off`.
fn mem(off: usize) -> usize {
    (&raw mut MEMORY).expose_provenance() + off
}

pub fn init() {
    unsafe { kern_miri_dma_map(mem(0), (&raw mut MEMORY).cast(), size_of::<Memory>(), BOTH) }
}

pub fn mr32(off: usize) -> u32 {
    rd32(mem(off))
}

pub fn mr16(off: usize) -> u16 {
    rd16(mem(off))
}

pub fn mr8(off: usize) -> u8 {
    rd8(mem(off))
}

pub fn m64(off: usize, value: u64) {
    m32(off, value as u32);
    m32(off + 4, (value >> 32) as u32);
}

pub fn m32(off: usize, value: u32) {
    wr32(mem(off), value)
}

pub fn m16(off: usize, value: u16) {
    wr16(mem(off), value)
}

pub fn m8(off: usize, value: u8) {
    wr8(mem(off), value)
}

/// The address of a place, to memory and to a pair of registers.
pub fn maddr(off: usize, target: usize) {
    m64(off, mem(target) as u64)
}

pub fn wraddr(reg: usize, target: usize) {
    wr32(reg, mem(target) as u32);
    wr32(reg + 4, 0);
}

pub fn zero(off: usize, len: usize) {
    let words = if off % 4 == 0 { len / 4 } else { 0 };
    for i in 0..words {
        m32(off + 4 * i, 0);
    }
    for i in 4 * words..len {
        m8(off + i, 0);
    }
}

pub fn fill(off: usize, len: usize, seed: usize) {
    for i in 0..len {
        m8(off + i, (seed * 31 + i + (i >> 8)) as u8);
    }
}

pub fn text(off: usize, text: &str) {
    for (i, byte) in text.bytes().enumerate() {
        m8(off + i, byte);
    }
}

/// FNV-1a.
pub fn hash(off: usize, len: usize) -> u32 {
    (0..len).fold(0x811c_9dc5, |h: u32, i| (h ^ u32::from(mr8(off + i))).wrapping_mul(0x0100_0193))
}

/// Until the 2 bytes at `off` are `value`; says so if they do not become that.
pub fn wait(off: usize, value: u16) {
    for _ in 0..10_000 {
        if mr16(off) == value {
            return;
        }
        std::hint::spin_loop();
    }
    line("timeout", mr16(off).into());
}

pub fn settle() {
    for _ in 0..100 {
        std::hint::spin_loop();
    }
}
