//! What atomic accesses to raw bytes released.
//!
//! The race detector keeps its clocks with the allocations of the interpreter.
//! Untyped pages, such as those of user memory, are in none: no data race is
//! checked on them, but the atomic accesses that the kernel
//! (`kernel_atomic_u32`) and user programs (`shims/kmiri_user_flow.rs`) make
//! there synchronize. This is what a load of these bytes acquires, by the
//! physical address that the access went to, whichever address and whichever
//! TLB entry led there, and whoever stored it.

use std::collections::BTreeMap;
use std::ops::Range;

use super::{physical_mem, physical_mem_mut};
use crate::concurrency::VClock;
use crate::*;

/// Ranges of physical memory that do not overlap (the start, then the end),
/// with the clock that the last write there released. A byte in no range has none.
#[derive(Debug, Default)]
pub struct RawClocks(BTreeMap<u64, (u64, VClock)>);

impl RawClocks {
    pub const fn new() -> Self {
        Self(BTreeMap::new())
    }

    /// The ranges that overlap `range`, cut to it.
    pub fn within(&self, range: Range<u64>) -> Vec<(Range<u64>, VClock)> {
        if self.0.is_empty() {
            return Vec::new();
        }
        let first = self.0.range(..=range.start).next_back().map_or(range.start, |(&at, _)| at);
        self.0
            .range(first..range.end)
            .filter(|&(_, &(end, _))| end > range.start)
            .map(|(&at, (end, clock))| (at.max(range.start)..(*end).min(range.end), clock.clone()))
            .collect()
    }

    /// Something else than an atomic access wrote `range`, or its bytes have a
    /// new life: nothing is acquired there.
    pub fn clear(&mut self, range: Range<u64>) {
        if self.0.is_empty() || range.is_empty() {
            return;
        }
        let first = self.0.range(..=range.start).next_back().map_or(range.start, |(&at, _)| at);
        let over: Vec<u64> = self
            .0
            .range(first..range.end)
            .filter(|&(_, &(end, _))| end > range.start)
            .map(|(&at, _)| at)
            .collect();
        for at in over {
            let (end, clock) = self.0.remove(&at).unwrap();
            // What of it is outside the range stays.
            if range.end < end {
                self.0.insert(range.end, (end, clock.clone()));
            }
            if at < range.start {
                self.0.insert(at, (range.start, clock));
            }
        }
    }

    /// A write to `range` released `clock`.
    pub fn set(&mut self, range: Range<u64>, clock: VClock) {
        self.clear(range.clone());
        if !range.is_empty() && clock != VClock::default() {
            self.0.insert(range.start, (range.end, clock));
        }
    }
}

fn range(paddr: usize, len: usize) -> Range<u64> {
    paddr as u64..(paddr + len) as u64
}

/// An atomic load of the `len` raw bytes at `paddr` acquires what the stores
/// released that left them.
pub fn raw_load_acquire<'tcx>(
    this: &MiriInterpCx<'tcx>,
    paddr: usize,
    len: usize,
) -> InterpResult<'tcx> {
    for (_, clock) in physical_mem().raw_clocks.within(range(paddr, len)) {
        this.acquire_clock(&clock)?;
    }
    interp_ok(())
}

/// A read that is not atomic found the `len` raw bytes at `paddr`. One from outside
/// the kernel's Rust code is what a relaxed load would be.
pub fn raw_read(this: &MiriInterpCx<'_>, paddr: usize, len: usize) {
    for (_, clock) in physical_mem().raw_clocks.within(range(paddr, len)) {
        this.outside_read_clock(&clock);
    }
}

/// An atomic store wrote the `len` raw bytes at `paddr`: it releases what the
/// active thread did.
pub fn raw_store_release<'tcx>(
    this: &MiriInterpCx<'tcx>,
    paddr: usize,
    len: usize,
) -> InterpResult<'tcx> {
    if let Some(clock) = this.release_clock(|clock| clock.clone())? {
        physical_mem_mut().raw_clocks.set(range(paddr, len), clock);
    }
    interp_ok(())
}

/// As [`raw_store_release`] for the write of a read-modify-write, which goes on
/// with the release sequence of the bytes. `before` is what they had
/// ([`RawClocks::within`]) before the write.
pub fn raw_rmw_release<'tcx>(
    this: &MiriInterpCx<'tcx>,
    paddr: usize,
    len: usize,
    before: Vec<(Range<u64>, VClock)>,
) -> InterpResult<'tcx> {
    raw_store_release(this, paddr, len)?;
    let clocks = &mut physical_mem_mut().raw_clocks;
    for (part, mut clock) in before {
        for (_, released) in clocks.within(part.clone()) {
            clock.join(&released);
        }
        clocks.set(part, clock);
    }
    interp_ok(())
}

/// A write that is not atomic left the `len` raw bytes at `paddr`: it ends
/// their release sequences. One from outside the kernel's Rust code is what a
/// relaxed store would be, so it releases what a fence before it did.
pub fn raw_written(this: &MiriInterpCx<'_>, paddr: usize, len: usize) {
    let clocks = &mut physical_mem_mut().raw_clocks;
    match this.outside_write_clock() {
        Some(clock) => clocks.set(range(paddr, len), clock),
        None => clocks.clear(range(paddr, len)),
    }
}
