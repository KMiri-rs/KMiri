//! A translation lookaside buffer (TLB) for each CPU.
//!
//! A CPU caches the translations it has used. Once it has one for an address,
//! it no longer looks at the page table for that address until the kernel
//! flushes the entry (`kern_miri_tlb_flush_addr`, `kern_miri_tlb_flush_all`).
//! A kernel that changes a mapping without flushing it on every CPU that may
//! have cached it leaves those CPUs accessing the old frame.
//!
//! With `[tlb]` in the KMiri config, every translation through the page table
//! goes through the TLB of the CPU that executes. An access through an entry
//! that the page table no longer backs is a stale use ([`StaleTlbUse`]): it
//! reaches the frame of the entry, as on hardware. If that frame was freed
//! after the CPU cached the entry, the access breaks a rule of the machine (the frame
//! is, or may at any time be, someone else's memory). Otherwise it is reported
//! as a warning, once for each entry.
//!
//! Simplifications:
//! - A CPU caches every translation it uses and never evicts one by itself.
//!   Hardware may drop an entry at any time, which only hides stale uses.
//! - A write through an entry that was cached read-only walks the page table
//!   again. Hardware may instead raise a page fault for the kernel to retry.
//! - Only translations that follow the hardware rules are cached
//!   (`PageTable::leaf`): the boot page table that KMiri sets up is not.
//! - Setting the root page table flushes nothing. A port does what its
//!   architecture does (x86 flushes the entries that are not global).
//! - The accesses of a scripted user program (`shims/kmiri_user.rs`) are
//!   checked against the page table itself: one that the page table no
//!   longer allows faults, also when the TLB still has an entry for it.

use std::collections::BTreeMap;

use serde::Deserialize;

use super::{PageTable, page_size};

/// `[tlb]` in the KMiri config: every CPU has a TLB.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TlbConfigToml {}

/// A leaf entry of a page table: the page of `size` bytes at virtual address
/// `vbase` is the memory at physical address `pbase`.
#[derive(Clone, Copy, Debug)]
pub struct Leaf {
    pub vbase: usize,
    pub pbase: usize,
    pub size: usize,
    /// Every entry on the way to the leaf, and the leaf, allow writes.
    pub writable: bool,
    /// The leaf is global: it stays when the entries of an address space are flushed.
    pub global: bool,
}

struct Entry {
    leaf: Leaf,
    /// The clock (`TlbState::clock`) when the CPU cached the entry.
    cached_at: u64,
    /// A stale use of the entry has been reported as a warning.
    reported: bool,
}

/// An access that went through a TLB entry that the page table no longer backs.
#[derive(Clone, Debug)]
pub struct StaleTlbUse {
    pub cpu: usize,
    pub vaddr: usize,
    /// Where the entry sent the access.
    pub paddr: usize,
    /// What the page table translates the address to now.
    pub now: Option<usize>,
    /// The frame at `paddr` was freed after the CPU cached the entry.
    pub frame_freed: bool,
}

/// The TLBs of the machine.
#[derive(Default)]
pub struct TlbState {
    /// The entries of each CPU, by the base address and the size of their page.
    cpus: BTreeMap<usize, BTreeMap<(usize, usize), Entry>>,
    /// Counts the entries cached and the frames freed, to order them.
    clock: u64,
    /// For each page frame that was freed, by its number: the clock then.
    freed_at: BTreeMap<usize, u64>,
    /// The latest stale use that has not been reported yet.
    stale: Option<StaleTlbUse>,
}

impl TlbState {
    /// The physical address that `cpu` translates `vaddr` to. `walked` is what
    /// its page table `page_table` translates the address to now; `write`
    /// tells whether the access needs a writable translation.
    pub fn translate(
        &mut self,
        cpu: usize,
        page_table: &PageTable,
        vaddr: usize,
        write: bool,
        walked: Option<usize>,
    ) -> Option<usize> {
        let entries = self.cpus.entry(cpu).or_default();
        // The three page sizes of a four-level page table.
        let key = (0..3)
            .map(|level| page_size() << (9 * level))
            .map(|size| (vaddr & !(size - 1), size))
            .find(|key| entries.contains_key(key));
        if let Some(key) = key {
            let entry = entries.get_mut(&key).unwrap();
            if !write || entry.leaf.writable {
                let paddr = entry.leaf.pbase + (vaddr - entry.leaf.vbase);
                if walked != Some(paddr) {
                    let frame_freed = self
                        .freed_at
                        .get(&(paddr / page_size()))
                        .is_some_and(|&freed_at| freed_at > entry.cached_at);
                    if frame_freed || !entry.reported {
                        entry.reported = true;
                        self.stale =
                            Some(StaleTlbUse { cpu, vaddr, paddr, now: walked, frame_freed });
                    }
                }
                return Some(paddr);
            }
            // A write through an entry that was cached read-only: the CPU
            // walks the page table again.
            entries.remove(&key);
        }
        if let Some(paddr) = walked
            && let Some(leaf) = page_table.leaf(vaddr)
            && leaf.pbase + (vaddr - leaf.vbase) == paddr
        {
            self.clock += 1;
            entries
                .insert((leaf.vbase, leaf.size), Entry { leaf, cached_at: self.clock, reported: false });
        }
        walked
    }

    /// The `count` page frames from physical address `paddr` on were freed.
    pub fn frames_freed(&mut self, paddr: usize, count: usize) {
        self.clock += 1;
        for frame in 0..count {
            self.freed_at.insert(paddr / page_size() + frame, self.clock);
        }
    }

    /// Drops what `cpu` cached for the page at `vaddr`.
    pub fn flush_addr(&mut self, cpu: usize, vaddr: usize) {
        if let Some(entries) = self.cpus.get_mut(&cpu) {
            entries.retain(|_, entry| {
                !(entry.leaf.vbase..entry.leaf.vbase + entry.leaf.size).contains(&vaddr)
            });
        }
    }

    /// Drops everything `cpu` cached; the entries of global pages only with `global`.
    pub fn flush_all(&mut self, cpu: usize, global: bool) {
        if let Some(entries) = self.cpus.get_mut(&cpu) {
            entries.retain(|_, entry| entry.leaf.global && !global);
        }
    }

    /// The latest stale use that has not been reported yet, to report it.
    pub fn take_stale(&mut self) -> Option<StaleTlbUse> {
        self.stale.take()
    }
}
