//! Objects that a kernel's own allocator hands out from a memory pool.
//!
//! A `[[pool]]` in the KMiri config is memory that an allocator of the kernel
//! manages. The allocator runs unchanged and reaches the pool through
//! addresses. A kernel with a page table instead hands out objects from pages
//! it allocated through `kern_miri_alloc_pages`: from a block that it made a
//! pool (`kern_miri_pool_born`), or from untyped pages starting at a page
//! boundary. At the boundary of the allocator, the kernel tells KMiri which
//! blocks it hands out and which it takes back:
//!
//! - `kern_miri_object_born(ptr, size, align)`, after the allocator returned a
//!   block: KMiri makes an allocation of exactly `size` uninitialized bytes at
//!   `ptr` and returns a pointer to it, which the kernel gives to its caller.
//! - `kern_miri_object_died(ptr, size, align)`, before the block goes back to
//!   the allocator: the allocation ends and the pool bytes it covered become
//!   uninitialized. The returned pointer only carries the address; the
//!   allocator uses it to reach the free block in the pool. `size` and `align`
//!   are the layout that the caller gives back, as in Rust's
//!   `GlobalAlloc::dealloc`: one other than the object was made with is
//!   reported, as Miri reports it for `__rust_dealloc`. A caller that is not
//!   told the layout, such as C's `free`, gives `LAYOUT_UNKNOWN` for both.
//! - `kern_miri_object_realloc_begin(ptr)` and
//!   `kern_miri_object_realloc_end(old, new, size, align)` around a
//!   reallocation. In between, the old object is left out of address lookups,
//!   so the allocator reaches the block through the pool, which then shows what
//!   the object holds (as the memory does natively). `begin` returns a pointer
//!   that only carries the address, for the kernel to pass to its allocator, as
//!   `kern_miri_object_died` does. On success the old
//!   object ends and the new one keeps the initialization state and provenance
//!   of the first `min(old size, new size)` bytes of the old one; on failure
//!   (`new` is null) the old object stays. Only objects in a pool can be
//!   reallocated. In between, the allocator may give up the old block, or a
//!   part of it, and hand it out again (to another CPU, or to an interrupt
//!   handler). The old object ends then: the new owner uses the block, and an
//!   access through the old pointer is a use-after-free. `end` reports it if
//!   the object turns out to have stayed where the block was handed out.
//!
//! A kernel whose allocators are layered, a page allocator below an allocator
//! of smaller objects, announces a block of the lower one as a pool of its
//! own:
//!
//! - `kern_miri_pool_born(ptr, size, align)`, after the lower allocator handed
//!   out a block: the block is a pool from now on, of `size` uninitialized
//!   bytes. Its owner uses it through addresses, as a whole, or as the memory
//!   of another allocator, which hands out objects from it as from a
//!   `[[pool]]`.
//! - `kern_miri_pool_died(ptr, size)`, before `size` bytes at `ptr` go back
//!   to the lower allocator: a whole block, a part of one (a page allocator
//!   takes a block of eight pages back page by page), or several blocks at
//!   once. Every byte must be in a live pool. Those bytes end, and so does
//!   every object still in them, as if freed: a later access to them is a
//!   use-after-free, and a second `kern_miri_pool_died` a double free. What
//!   is left of a pool stays, each remainder a pool of its own for
//!   `kern_miri_pool_died`, and still one block for an access, which may
//!   span remainders but not the bytes that ended.
//!
//! The frames under a block need not follow each other in physical memory, as
//! long as they are mapped at consecutive addresses, and may belong to a block of the
//! lower allocator at another address (the linear mapping) already. See
//! `vmap.rs`. An object can lie across the end of a block and the start of the
//! next one, if they are mapped one after the other. Only two blocks at the same
//! address overlap.
//!
//! An address resolves to the innermost live allocation: a local variable, the
//! object holding it, and only then the pool. An access by address that starts
//! where an object starts but reaches past its end, and fits in the pool, is to
//! the pool: an allocator that keeps its bookkeeping in the block it carves
//! objects from (a slab page with a header) reaches the whole block that way
//! while the first object is handed out.
//!
//! The memory of an object may hold the stack of a thread. When that memory is
//! freed, the thread ends without running again; freeing it while the thread
//! runs on a CPU is reported.

use std::alloc::Layout;
use std::ops::Range;

use rustc_abi::Size;
use rustc_middle::mir::interpret::alloc_range;

use super::expose_tag;
use crate::concurrency::{AllocDataRaceHandler, GlobalDataRaceHandler, data_race};
use crate::mirch::{PageState, TypedKind};
use crate::*;

/// An object between `kern_miri_object_realloc_begin` and
/// `kern_miri_object_realloc_end`.
pub struct SuspendedObject {
    /// The thread that reallocates it.
    thread: ThreadId,
    /// The pointer that the kernel gave to `begin`.
    ptr: Pointer,
    paddr: u64,
    size: u64,
    pub(super) alloc_id: AllocId,
    /// The parts of its block, by physical address, that the allocator has
    /// handed out again since `begin`.
    reused: Vec<Range<u64>>,
    /// Once the object has ended: the initialization state and provenance that
    /// it had, for the new object.
    contents: Option<Allocation<Provenance, (), MiriAllocBytes>>,
}

impl std::fmt::Debug for SuspendedObject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?} at {:#x}, reused {:x?}", self.alloc_id, self.paddr, self.reused)
    }
}

impl SuspendedObject {
    /// Whether a byte of its block is in the physical range.
    pub(super) fn is_in(&self, range: Range<u64>) -> bool {
        self.paddr < range.end && range.start < self.paddr + self.size.max(1)
    }
}

impl VisitProvenance for SuspendedObject {
    fn visit_provenance(&self, visit: &mut VisitWith<'_>) {
        self.ptr.visit_provenance(visit);
        if let Some(contents) = &self.contents {
            for prov in contents.provenance().provenances() {
                prov.visit_provenance(visit);
            }
        }
    }
}

impl<'tcx> EvalContextExt<'tcx> for crate::MiriInterpCx<'tcx> {}
pub trait EvalContextExt<'tcx>: crate::MiriInterpCxExt<'tcx> {
    /// The allocation that stands for the pool holding `paddr`, made on first use.
    fn pool_alloc_at(&self, paddr: u64) -> Option<AllocId> {
        let ecx = self.eval_context_ref();
        if let Some((_, _, id)) = ecx.dyn_pool_at(paddr) {
            return Some(id);
        }
        let pool = ecx.machine.kmiri_toml.as_ref()?.pool_containing(paddr as usize)?;
        let base = pool.base_addr as u64;
        if let Some(id) = ecx.machine.alloc_addresses.borrow().pool_allocs.get(&base) {
            return Some(*id);
        }
        let mut allocation = mirch::create_allocation_at(
            pool.base_addr,
            Layout::from_size_align(pool.size, mirch::page_size()).unwrap(),
            ecx.machine.get_default_alloc_params(),
        );
        // Nothing has been written to the pool yet.
        allocation.write_uninit(ecx, alloc_range(Size::ZERO, Size::from_bytes(pool.size)));
        let alloc_id = ecx.tcx.reserve_alloc_id();
        let kind = MemoryKind::Machine(MiriMemoryKind::Pool);
        let extra =
            MiriMachine::init_allocation(ecx, alloc_id, kind, allocation.size(), allocation.align)
                .unwrap();
        ecx.memory.alloc_map().insert(alloc_id, (kind, allocation.with_extra(extra)));
        {
            let mut global_state = ecx.machine.alloc_addresses.borrow_mut();
            // Not in `int_to_ptr_map`: the pool is only the last resort of an
            // address lookup, after every allocation placed inside it.
            global_state.base_paddr.insert(alloc_id, base);
            global_state.exposed.insert(alloc_id);
            global_state.pool_allocs.insert(base, alloc_id);
        }
        expose_tag(pool.base_addr, alloc_id, ecx);
        Some(alloc_id)
    }

    /// The physical address and length of the `[initrd]`, or `(0, 0)` without one. Puts
    /// the file in firmware-reserved memory, as a boot loader does before the
    /// kernel starts (`boot_blob`); called once (`mirch/boot_info.rs`).
    fn initrd(&mut self) -> InterpResult<'tcx, (u64, u64)> {
        let this = self.eval_context_mut();
        let Some(initrd) = this.machine.kmiri_toml.as_ref().and_then(|toml| toml.initrd()).cloned()
        else {
            return interp_ok((0, 0));
        };
        let len = initrd.contents.len() as u64;
        let base = this.boot_blob(&initrd.contents, initrd.base_addr, "`[initrd]`")?;
        interp_ok((base, len))
    }

    /// Puts `contents` in firmware-reserved memory of the memory map, at
    /// `base_addr` if given, else at the end of the first reserved region it
    /// fits in, page-aligned and clear of the earlier boot blobs; returns where. The pages are one exposed allocation that the
    /// kernel reads through any address mapping to it.
    fn boot_blob(
        &mut self,
        contents: &[u8],
        base_addr: Option<u64>,
        what: &str,
    ) -> InterpResult<'tcx, u64> {
        let this = self.eval_context_mut();
        let len = contents.len() as u64;
        let page = mirch::page_size() as u64;
        let size = len.next_multiple_of(page).max(page);
        let taken: Vec<(u64, u64)> = this.machine.boot_blobs.borrow().clone();
        let clear = |base: u64| {
            taken.iter().all(|&(start, len)| base + size <= start || start.saturating_add(len) <= base)
        };
        let base = base_addr.or_else(|| {
            mirch::memory_map()
                .iter()
                .filter(|entry| entry.kind == mirch::MemoryMapKind::Reserved && entry.len >= size)
                .find_map(|entry| {
                    // The highest page-aligned place in the region that is clear.
                    let mut base = (entry.base + entry.len - size) / page * page;
                    while base >= entry.base {
                        if clear(base) {
                            return Some(base);
                        }
                        base = base.checked_sub(page)?;
                    }
                    None
                })
        });
        let fits = |base: u64| {
            base % page == 0
                && clear(base)
                && mirch::memory_map().iter().any(|entry| {
                    entry.kind == mirch::MemoryMapKind::Reserved
                        && entry.base <= base
                        && base + size <= entry.base + entry.len
                })
        };
        let Some(base) = base.filter(|&base| fits(base)) else {
            throw_unsup_format!(
                "the {what} ({len} bytes) needs page-aligned reserved memory of the memory map, clear of the other boot data, at its `base_addr` if given"
            );
        };
        // SAFETY: the range lies in a region of the memory map, which lies in
        // the simulated physical memory.
        unsafe {
            std::ptr::copy_nonoverlapping(
                contents.as_ptr(),
                mirch::paddr_to_mem(base as usize),
                contents.len(),
            );
        }
        let allocation = mirch::create_allocation_at(
            base as usize,
            Layout::from_size_align(size as usize, page as usize).unwrap(),
            this.machine.get_default_alloc_params(),
        );
        this.insert_kernel_allocation(base as usize, base as usize, allocation, None);
        this.machine.boot_blobs.borrow_mut().push((base, size));
        interp_ok(base)
    }

    /// The live object that holds `paddr`: its base, size and allocation.
    fn live_object_at(&self, paddr: u64) -> Option<(u64, u64, AllocId)> {
        let global_state = self.eval_context_ref().machine.alloc_addresses.borrow();
        let (&base, &(size, id)) = global_state.objects.range(..=paddr).next_back()?;
        (paddr - base < size).then_some((base, size, id))
    }

    /// The last resort of an address lookup: the object, else the pool, that
    /// holds `paddr`.
    fn kernel_object_or_pool_at(&self, paddr: u64) -> Option<AllocId> {
        if let Some((_, _, id)) = self.live_object_at(paddr) {
            return Some(id);
        }
        self.pool_alloc_at(paddr)
    }

    /// The live pool of `kern_miri_pool_born` that holds `paddr`: its base,
    /// size and allocation.
    fn dyn_pool_at(&self, paddr: u64) -> Option<(u64, u64, AllocId)> {
        let global_state = self.eval_context_ref().machine.alloc_addresses.borrow();
        let (&base, &(size, id, _)) = global_state.dyn_pools.range(..=paddr).next_back()?;
        (paddr - base < size).then_some((base, size, id))
    }

    /// The pool that an access of `size` bytes by address at `paddr` is to,
    /// when `alloc_id`, which the address resolves to, is an object that
    /// starts there and is smaller, and the access fits in the pool holding it.
    fn pool_for_access_past_object(
        &self,
        alloc_id: AllocId,
        paddr: u64,
        size: u64,
    ) -> Option<AllocId> {
        let ecx = self.eval_context_ref();
        let (object_size, object_id) =
            ecx.machine.alloc_addresses.borrow().objects.get(&paddr).copied()?;
        if object_id != alloc_id || size <= object_size {
            return None;
        }
        let pool_id = ecx.pool_alloc_at(paddr)?;
        let base = ecx.machine.alloc_addresses.borrow().base_paddr[&pool_id];
        let pool_size = ecx.get_alloc_info(pool_id).size.bytes();
        (paddr + size <= base + pool_size).then_some(pool_id)
    }

    /// `kern_miri_pool_born`: a lower allocator handed out `size` bytes at
    /// `ptr`, which are a pool from now on.
    fn kernel_pool_born(&mut self, ptr: Pointer, size: u64, align: u64) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let addr = ptr.addr().bytes();
        if size == 0 {
            throw_unsup_format!("KMiri: a pool of 0 bytes at {addr:#x}");
        }
        if this.is_mapped_block(addr, size)? {
            return this.kernel_mapped_block_born(addr, size, align);
        }
        let paddr = this.object_paddr(addr)?;
        if let Some((base, len)) = this.dyn_pool_overlapping(paddr, paddr.saturating_add(size)) {
            throw_machine_rule!(
                Frame,
                "the allocator handed out the block {addr:#x}..{:#x}, which overlaps the live pool at physical address {base:#x}..{:#x}",
                addr.saturating_add(size),
                base + len
            );
        }
        // With a page table and outside a `[[pool]]`, the block is page frames
        // that the page allocator handed out (`kern_miri_alloc_pages`).
        let on_frames = this.machine.is_page_table_enabled()
            && this
                .machine
                .kmiri_toml
                .as_ref()
                .is_none_or(|toml| toml.pool_containing(paddr as usize).is_none());
        if on_frames {
            let page_size = mirch::page_size() as u64;
            if paddr % page_size != 0 || size % page_size != 0 {
                throw_unsup_format!(
                    "KMiri: the pool {addr:#x}..{:#x} on page frames does not cover whole pages",
                    addr.saturating_add(size)
                );
            }
            for page in (paddr..paddr + size).step_by(page_size as usize) {
                mirch::check_page_state(page as usize, PageState::Untyped)?;
            }
        }
        this.check_new_object(addr, paddr, size, align)?;
        if on_frames {
            // A user view that still holds one of the frames ends here, not later: what it
            // gives back is what was there before the pool, and not an access to the pool.
            // An untyped frame keeps what atomic stores released, but no accesses: a race of
            // one through the view with the birth of the pool is not found.
            this.end_user_views_on(paddr, paddr + size)?;
        }
        let allocation = if on_frames {
            // The frames become the pool as they are: the pool holds their
            // bytes, initialized where the frames were written (a page
            // allocator may zero a frame before it hands it out).
            mirch::create_allocation_at(
                paddr as usize,
                Layout::from_size_align(size as usize, align as usize).unwrap(),
                this.machine.get_default_alloc_params(),
            )
        } else {
            this.new_object_allocation(paddr, size, align)
        };
        let alloc_id = this.tcx.reserve_alloc_id();
        let kind = MemoryKind::Machine(MiriMemoryKind::Pool);
        let mut extra =
            MiriMachine::init_allocation(this, alloc_id, kind, allocation.size(), allocation.align)
                .unwrap();
        // A `[[pool]]` exists from the start. This block exists from now on:
        // an access that is not synchronized with the call races with it, as
        // with the creation of any allocation.
        if let (GlobalDataRaceHandler::Vclocks(data_race), AllocDataRaceHandler::Vclocks(clocks, _)) =
            (&this.machine.data_race, &mut extra.data_race)
        {
            let now = data_race.active_thread_now(&this.machine.threads);
            *clocks = data_race::AllocState::new_allocation_made_at(allocation.size(), now);
        }
        this.memory.alloc_map().insert(alloc_id, (kind, allocation.with_extra(extra)));
        {
            let mut global_state = this.machine.alloc_addresses.borrow_mut();
            // Not in `int_to_ptr_map`, as a `[[pool]]`.
            global_state.base_paddr.insert(alloc_id, paddr);
            global_state.exposed.insert(alloc_id);
            global_state.dyn_pools.insert(paddr, (size, alloc_id, addr));
        }
        if on_frames {
            // The frames are no longer raw memory: what only works on untyped
            // pages (a volatile access to raw bytes) does not reach under the
            // pool.
            let page_size = mirch::page_size();
            let state = PageState::Typed { page_type: TypedKind::Pool };
            for page in (paddr as usize..(paddr + size) as usize).step_by(page_size) {
                mirch::set_page_state(page, state);
            }
        }
        expose_tag(paddr as usize, alloc_id, this);
        interp_ok(())
    }

    /// `kern_miri_pool_died`: `size` bytes at `ptr`, all in live pools,
    /// go back to the lower allocator.
    fn kernel_pool_died(&mut self, ptr: Pointer, size: u64) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let addr = ptr.addr().bytes();
        if size == 0 {
            throw_unsup_format!("KMiri: freeing 0 bytes of a pool at {addr:#x}");
        }
        mirch::check_freed_at(this, addr, size, mirch::Freed::Pool)?;
        let end = addr.saturating_add(size);
        if !this.machine.alloc_addresses.borrow().mapped_blocks_in(addr, end).is_empty() {
            return this.pools_died_one_by_one(addr, end);
        }
        let paddr = this.object_paddr(addr)?;
        let end = paddr.saturating_add(size);
        let mut covered = paddr;
        while covered < end {
            let Some((base, len, _)) = this.dyn_pool_at(covered) else {
                throw_machine_rule!(
                    Frame,
                    "freeing {addr:#x}..{:#x}, but {:#x} is not in a live pool: it was already freed, or never handed out",
                    addr.saturating_add(size),
                    addr + (covered - paddr)
                );
            };
            covered = base + len;
        }
        this.end_dyn_pool_range(paddr, end)
    }

    /// `kernel_pool_died` of `addr..end` where not all of it lies in physical memory as it is.
    fn pools_died_one_by_one(&mut self, addr: u64, end: u64) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        // An object that lies in several blocks ends with any of them.
        let blocks = this.machine.alloc_addresses.borrow().mapped_blocks_in(addr, end);
        for (_, _, id) in blocks {
            this.end_objects_across(id)?;
        }
        let mut at = addr;
        while at < end {
            let mapped = this.machine.alloc_addresses.borrow().vmap_at(at);
            if let Some(id) = mapped {
                let (block, len) = this.mapped_block_at(at).unwrap();
                this.kernel_mapped_block_died(id, addr, end)?;
                at = block + len;
            } else if let Some((block, paddr, len)) = this.plain_block_at(at) {
                let next = end.min(block + len);
                this.end_dyn_pool_range(paddr + (at - block), paddr + (next - block))?;
                at = next;
            } else {
                throw_machine_rule!(
                    Frame,
                    "freeing {addr:#x}..{end:#x}, but {at:#x} is not in a live pool: it was already freed, or never handed out"
                );
            }
        }
        this.end_threads_on_stack(addr..end)
    }

    /// Ends the bytes `start..end` of the live pools that hold them. A pool
    /// that is only partly in the range is split first and keeps the rest.
    fn end_dyn_pool_range(&mut self, start: u64, end: u64) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        for at in [start, end] {
            if let Some((base, size, id)) = this.dyn_pool_at(at)
                && base < at
            {
                let mut global_state = this.machine.alloc_addresses.borrow_mut();
                let addr = global_state.dyn_pools[&base].2;
                global_state.dyn_pools.insert(base, (at - base, id, addr));
                global_state.dyn_pools.insert(at, (base + size - at, id, addr + (at - base)));
                global_state.split_pools.insert(id);
            }
        }
        let pools: Vec<u64> = this
            .machine
            .alloc_addresses
            .borrow()
            .dyn_pools
            .range(start..end)
            .map(|(&base, _)| base)
            .collect();
        for base in pools {
            this.end_dyn_pool(base)?;
        }
        interp_ok(())
    }

    /// A user view ends with a frame it holds (`vmap.rs`): ends those that hold one in
    /// `start..end` of physical memory, which goes back to its allocator.
    fn end_user_views_on(&mut self, start: u64, end: u64) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        loop {
            let view = {
                let global_state = this.machine.alloc_addresses.borrow();
                global_state.vmap_frame_in(start, end).and_then(|(frame, _)| {
                    let id = global_state.vmap_frames[&frame].0;
                    global_state.vmap_objects[&id].root.is_some().then_some(id)
                })
            };
            let Some(id) = view else { return interp_ok(()) };
            this.end_vmap_object(id)?;
        }
    }

    /// Ends the live pool that starts at `paddr`, and every object still in it.
    /// The pool can be what is left of a block that went back in parts: the
    /// allocation of the block ends with the last of them.
    fn end_dyn_pool(&mut self, paddr: u64) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let size = this.machine.alloc_addresses.borrow().dyn_pools[&paddr].0;
        this.end_user_views_on(paddr, paddr + size)?;
        this.no_mapped_block_on(paddr, paddr + size)?;
        let (size, pool_id, addr) =
            this.machine.alloc_addresses.borrow_mut().dyn_pools.remove(&paddr).unwrap();
        // An object still in the pool ends with it, as if freed: a later
        // access through it is a use-after-free, a later free a double free. If
        // this is a part of a block, that includes an object that starts in an
        // earlier part.
        this.end_objects_on(paddr, paddr + size)?;
        this.end_threads_on_stack(addr..addr + size)?;
        // Page frames that the ended bytes cover entirely are raw memory
        // again, with nothing written to them.
        {
            let page_size = mirch::page_size();
            let first = (paddr as usize).next_multiple_of(page_size);
            let last = (paddr + size) as usize / page_size * page_size;
            for page in (first..last).step_by(page_size) {
                if matches!(
                    mirch::physical_mem().page_states.get(page / page_size),
                    Some(PageState::Typed { page_type: TypedKind::Pool, .. })
                ) {
                    mirch::set_page_state(page, PageState::Untyped);
                    mirch::insert_init_mask(this, page, this.machine.get_default_alloc_params());
                }
            }
        }
        let info = this.get_alloc_info(pool_id);
        let (block_size, align) = (info.size.bytes(), info.align);
        let block_paddr = this.machine.alloc_addresses.borrow().base_paddr[&pool_id];
        let block_addr = addr - (paddr - block_paddr);
        {
            let mut global_state = this.machine.alloc_addresses.borrow_mut();
            if global_state
                .dyn_pools
                .range(block_paddr..block_paddr + block_size)
                .any(|(_, &(_, id, _))| id == pool_id)
            {
                // Other parts of the block are still live.
                return interp_ok(());
            }
            global_state.split_pools.remove(&pool_id);
        }
        let tag = this.object_root_tag(pool_id);
        this.deallocate_ptr(
            Pointer::new(
                Some(Provenance::Concrete { alloc_id: pool_id, tag }),
                Size::from_bytes(block_addr),
            ),
            Some((Size::from_bytes(block_size), align)),
            MemoryKind::Machine(MiriMemoryKind::Pool),
        )
    }

    /// A live pool of `kern_miri_pool_born` that overlaps the physical range
    /// `start..end`: its base and size.
    fn dyn_pool_overlapping(&self, start: u64, end: u64) -> Option<(u64, u64)> {
        let global_state = self.eval_context_ref().machine.alloc_addresses.borrow();
        let (&base, &(size, _, _)) =
            global_state.dyn_pools.range(..end.max(start + 1)).next_back()?;
        (base + size > start).then_some((base, size))
    }

    /// `kern_miri_object_born`: the allocator handed out `size` bytes at `ptr`.
    fn kernel_object_born(
        &mut self,
        ptr: Pointer,
        size: u64,
        align: u64,
    ) -> InterpResult<'tcx, Pointer> {
        let this = self.eval_context_mut();
        let addr = ptr.addr().bytes();
        if this.mapped_block_at(addr).is_some() {
            return this.mapped_object_born(addr, size, align);
        }
        let paddr = this.object_paddr(addr)?;
        if let Some((base, len, _)) = this.dyn_pool_at(paddr)
            && paddr.saturating_add(size) > base + len
            && this.machine.is_page_table_enabled()
        {
            this.join_blocks(addr, addr.saturating_add(size))?;
            if this.mapped_block_at(addr).is_some() {
                return this.mapped_object_born(addr, size, align);
            }
        }
        this.check_new_object(addr, paddr, size, align)?;
        this.reuse_suspended_blocks(addr, paddr, size)?;
        let allocation = this.new_object_allocation(paddr, size, align);
        interp_ok(this.insert_object(addr, paddr, size, allocation))
    }

    /// `kern_miri_object_died`: the object at `ptr`, of the layout `size` and
    /// `align`, goes back to the allocator. Without a layout both are
    /// `LAYOUT_UNKNOWN`.
    fn kernel_object_died(
        &mut self,
        ptr: Pointer,
        size: u64,
        align: u64,
    ) -> InterpResult<'tcx, Pointer> {
        let this = self.eval_context_mut();
        // `LAYOUT_UNKNOWN` is `usize::MAX` of the kernel.
        let unknown = this.target_usize_max();
        let layout = match (size == unknown, align == unknown) {
            (true, true) => None,
            (false, false) if align.is_power_of_two() => Some((size, align)),
            (false, false) =>
                throw_unsup_format!(
                    "KMiri: freeing a kernel object with alignment {align}, which is not a power of two"
                ),
            _ =>
                throw_unsup_format!(
                    "KMiri: freeing a kernel object with only one of size and alignment unknown: give both, or `LAYOUT_UNKNOWN` for both"
                ),
        };
        let addr = ptr.addr().bytes();
        let block = this.mapped_block_at(addr).map(|(block, _)| block);
        let (paddr, size, alloc_id) = match block {
            Some(block) => {
                let (size, alloc_id) = this.mapped_object_at(block, ptr)?;
                (0, size, alloc_id)
            }
            None => this.take_live_object(ptr, "freeing")?,
        };
        if let Some((given_size, given_align)) = layout {
            let align = this.get_alloc_info(alloc_id).align.bytes();
            if (given_size, given_align) != (size, align) {
                throw_ub_format!(
                    "incorrect layout on deallocation: the object at {addr:#x} has size {size} and alignment {align}, but gave size {given_size} and alignment {given_align}"
                );
            }
        }
        mirch::check_freed_at(this, addr, size, mirch::Freed::Object)?;
        this.end_threads_on_stack(addr..addr + size)?;
        if block.is_some() {
            this.end_mapped_object(ptr, addr, size, alloc_id)?;
        } else {
            this.mark_pool_uninit(paddr, size)?;
            this.free_object(ptr, alloc_id, size)?;
        }
        interp_ok(Pointer::new(Some(Provenance::Wildcard), Size::from_bytes(addr)))
    }

    /// `kern_miri_object_realloc_begin`: the allocator is about to reallocate
    /// the object at `ptr`. Returns the pointer for the allocator, which only
    /// carries the address.
    fn kernel_object_realloc_begin(&mut self, ptr: Pointer) -> InterpResult<'tcx, Pointer> {
        let this = self.eval_context_mut();
        let addr = ptr.addr().bytes();
        if let Some((block, _)) = this.mapped_block_at(addr) {
            throw_unsup_format!(
                "KMiri: reallocating the kernel object at {addr:#x}, in the block at {block:#x} over frames that do not follow each other"
            );
        }
        // Between `begin` and `end` the allocator reaches the block through the
        // pool, which shows what the object holds. Elsewhere nothing would.
        if this.pool_alloc_at(this.object_paddr(addr)?).is_none() {
            throw_unsup_format!(
                "KMiri: reallocating the kernel object at {addr:#x}, which is not in a pool"
            );
        }
        let (paddr, size, alloc_id) = this.take_live_object(ptr, "reallocating")?;
        let thread = this.active_thread();
        {
            let mut global_state = this.machine.alloc_addresses.borrow_mut();
            global_state.unmap_addr(paddr, alloc_id);
            global_state.suspended_objects.push(SuspendedObject {
                thread,
                ptr,
                paddr,
                size,
                alloc_id,
                reused: Vec::new(),
                contents: None,
            });
        }
        // The allocator now reaches the block through the pool: show it what
        // the object holds, so that copying through the pool moves the
        // contents (a copy of uninitialized bytes would not even move them).
        this.show_object_in_pool(paddr, size, alloc_id)?;
        interp_ok(Pointer::new(Some(Provenance::Wildcard), Size::from_bytes(addr)))
    }

    /// `kern_miri_object_realloc_end`: the allocator reallocated the object at
    /// `old` to `size` bytes at `new`, or failed if `new` is null. Returns the
    /// pointer for the caller: to the new object, or null.
    fn kernel_object_realloc_end(
        &mut self,
        old: Pointer,
        new: Pointer,
        size: u64,
        align: u64,
    ) -> InterpResult<'tcx, Pointer> {
        let this = self.eval_context_mut();
        let old_addr = old.addr().bytes();
        let old_paddr = this.object_paddr(old_addr)?;
        let thread = this.active_thread();
        // The last one: the block may have been handed out again to an
        // interrupt handler that reallocates it on top of this thread.
        let suspended = this
            .machine
            .alloc_addresses
            .borrow()
            .suspended_objects
            .iter()
            .rfind(|o| o.thread == thread && o.paddr == old_paddr)
            .map(|o| (o.size, o.alloc_id, o.reused.clone()));
        let Some((old_size, old_id, reused)) = suspended else {
            throw_unsup_format!(
                "KMiri: `kern_miri_object_realloc_end` for {old_addr:#x} without `kern_miri_object_realloc_begin`"
            );
        };
        // Where the object is now: in the old block if the reallocation failed.
        let new_addr = new.addr().bytes();
        let (now, now_size) = if new_addr == 0 {
            (old_paddr, old_size)
        } else {
            (this.object_paddr(new_addr)?, size)
        };
        if let Some(r) = reused.iter().find(|r| r.start < now + now_size && now < r.end) {
            throw_ub_format!(
                "the allocator handed out the memory at physical address {:#x}..{:#x} while it was reallocating the object there, which stayed at {now:#x}..{:#x}",
                r.start,
                r.end,
                now + now_size
            );
        }
        if new_addr == 0 {
            // The reallocation failed: the old object stays.
            let mut global_state = this.machine.alloc_addresses.borrow_mut();
            global_state.suspended_objects.retain(|o| o.alloc_id != old_id);
            global_state.set_exposed_kernel_padd(old_id, old_paddr as usize);
            global_state.objects.insert(old_paddr, (old_size, old_id));
            return interp_ok(Pointer::null());
        }

        // What the new object does not cover of the old one is freed.
        let old_paddr_end = old_paddr + old_size;
        for (start, end) in
            [(old_paddr, old_paddr_end.min(now)), (old_paddr.max(now + size), old_paddr_end)]
        {
            if start < end {
                mirch::check_freed(this, start, end - start, mirch::Freed::Object)?;
            }
        }

        // A stack in the part of the old block that the new one does not
        // cover is gone; one in the part they share stays where it is. What
        // was handed out again belongs to its new owner by now
        // (`reuse_suspended_blocks`).
        let old_end = old_addr + old_size;
        let mut others = vec![new_addr..new_addr.saturating_add(size)];
        others.extend(
            reused.iter().map(|r| r.start - old_paddr + old_addr..r.end - old_paddr + old_addr),
        );
        others.sort_by_key(|r| r.start);
        let mut start = old_addr;
        for other in others {
            this.end_threads_on_stack(start..old_end.min(other.start))?;
            start = start.max(other.end);
        }
        this.end_threads_on_stack(start..old_end)?;
        this.end_suspended_object(old_id)?;
        // The pool under the old block stays as the allocator left it: it may
        // have linked the block into a free list in between.

        this.check_new_object(new_addr, now, size, align)?;
        this.reuse_suspended_blocks(new_addr, now, size)?;
        let mut allocation = this.new_object_allocation(now, size, align);
        let contents = {
            let suspended = &mut this.machine.alloc_addresses.borrow_mut().suspended_objects;
            let pos = suspended.iter().position(|o| o.alloc_id == old_id).unwrap();
            suspended.remove(pos).contents.unwrap()
        };
        // The new object keeps what the old one held, as far as both reach.
        // Take it from the old object itself rather than from the copy the
        // allocator made.
        let kept = Size::from_bytes(old_size.min(size));
        if kept > Size::ZERO {
            let range = alloc_range(Size::ZERO, kept);
            allocation.init_mask_apply_copy(contents.init_mask().prepare_copy(range), range, 1);
            allocation.provenance_apply_copy(
                contents.provenance_prepare_copy(range, this),
                range,
                1,
            );
        }
        interp_ok(this.insert_object(new_addr, now, size, allocation))
    }

    /// Ends the object `alloc_id`, which is being reallocated, unless it has
    /// ended already; its contents stay noted for the new object.
    fn end_suspended_object(&mut self, alloc_id: AllocId) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let found = this
            .machine
            .alloc_addresses
            .borrow()
            .suspended_objects
            .iter()
            .find(|o| o.alloc_id == alloc_id && o.contents.is_none())
            .map(|o| (o.ptr, o.paddr, o.size));
        let Some((ptr, paddr, size)) = found else {
            return interp_ok(());
        };
        let align = this.get_alloc_info(alloc_id).align.bytes();
        let mut contents = this.new_object_allocation(paddr, size, align);
        if size > 0 {
            let old = this.get_alloc_raw(alloc_id)?;
            let range = alloc_range(Size::ZERO, Size::from_bytes(size));
            contents.init_mask_apply_copy(old.init_mask().prepare_copy(range), range, 1);
            contents.provenance_apply_copy(old.provenance_prepare_copy(range, this), range, 1);
        }
        this.free_object(ptr, alloc_id, size)?;
        let mut global_state = this.machine.alloc_addresses.borrow_mut();
        let object =
            global_state.suspended_objects.iter_mut().find(|o| o.alloc_id == alloc_id).unwrap();
        object.contents = Some(contents);
        interp_ok(())
    }

    /// The physical address of the block at the kernel address `addr`.
    fn object_paddr(&self, addr: u64) -> InterpResult<'tcx, u64> {
        match self.eval_context_ref().kernel_vaddr_to_paddr(addr) {
            Some(paddr) => interp_ok(paddr),
            None =>
                throw_machine_rule!(
                    Frame,
                    "the allocator used the block at {addr:#x}, which is not in memory"
                ),
        }
    }

    /// Checks that a block the allocator hands out lies in a pool (or, with a
    /// page table, on heap pages), is aligned, and overlaps no live object.
    fn check_new_object(&self, addr: u64, paddr: u64, size: u64, align: u64) -> InterpResult<'tcx> {
        let ecx = self.eval_context_ref();
        if !align.is_power_of_two() {
            throw_unsup_format!(
                "KMiri: a kernel object with alignment {align}, which is not a power of two"
            );
        }
        let Some(end) = addr.checked_add(size) else {
            throw_ub_format!(
                "the allocator handed out {size} bytes at {addr:#x}, past the end of the address space"
            );
        };
        if addr % align != 0 {
            throw_ub_format!(
                "the allocator handed out the block {addr:#x}..{end:#x}, which is not aligned to {align} bytes"
            );
        }
        let paddr_end = paddr + size;
        let pool =
            ecx.machine.kmiri_toml.as_ref().and_then(|toml| toml.pool_containing(paddr as usize));
        if let Some((base, len)) = ecx.dyn_pool_overlapping(paddr, paddr_end) {
            // In a pool of `kern_miri_pool_born`.
            if paddr < base || paddr_end > base + len {
                throw_machine_rule!(
                    Frame,
                    "the allocator handed out the block {addr:#x}..{end:#x}, which is not inside the pool at physical address {base:#x}..{:#x}",
                    base + len
                );
            }
        } else if pool.is_none() && ecx.machine.is_page_table_enabled() {
            ecx.check_object_on_heap_pages(addr, end, paddr, size)?;
        } else {
            if ecx.machine.kmiri_toml.is_none() {
                throw_unsup_format!("KMiri: kernel objects need a `[[pool]]` in the KMiri config");
            }
            if !pool.is_some_and(|pool| paddr_end <= (pool.base_addr + pool.size) as u64) {
                throw_machine_rule!(
                    Frame,
                    "the allocator handed out the block {addr:#x}..{end:#x}, which is not inside a pool"
                );
            }
        }
        let global_state = ecx.machine.alloc_addresses.borrow();
        let overlaps =
            |base: u64, len: u64| base < paddr_end.max(paddr + 1) && paddr < base + len.max(1);
        let live = global_state
            .objects
            .range(..paddr_end.max(paddr + 1))
            .next_back()
            .map(|(&base, &(len, _))| (base, len))
            .filter(|&(base, len)| overlaps(base, len));
        if let Some((base, len)) = live {
            throw_ub_format!(
                "the allocator handed out the block {addr:#x}..{end:#x}, which overlaps the live object at physical address {base:#x}..{:#x}",
                base + len
            );
        }
        interp_ok(())
    }

    /// The allocator hands out the `size` bytes at `addr` (physical `paddr`),
    /// maybe from the block of an object that it is reallocating: if it moved
    /// the object, it freed the old block before `kern_miri_object_realloc_end`
    /// tells so, and another CPU may get that block first. The old object ends
    /// now, and so does a thread whose stack was there. Whether the block was
    /// free shows at `kern_miri_object_realloc_end`.
    fn reuse_suspended_blocks(&mut self, addr: u64, paddr: u64, size: u64) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let mut ended = Vec::new();
        for object in &mut this.machine.alloc_addresses.borrow_mut().suspended_objects {
            let range = object.paddr.max(paddr)..(object.paddr + object.size).min(paddr + size);
            if range.is_empty() {
                continue;
            }
            ended.push((object.alloc_id, range.start - paddr + addr..range.end - paddr + addr));
            if !object.reused.contains(&range) {
                object.reused.push(range);
            }
        }
        for (alloc_id, range) in ended {
            this.end_threads_on_stack(range)?;
            this.end_suspended_object(alloc_id)?;
        }
        interp_ok(())
    }

    /// Checks that a block handed out by a kernel with a page table covers
    /// allocated untyped pages from a page boundary, and that it overlaps no
    /// allocation.
    fn check_object_on_heap_pages(
        &self,
        addr: u64,
        end: u64,
        paddr: u64,
        size: u64,
    ) -> InterpResult<'tcx> {
        let ecx = self.eval_context_ref();
        let page_size = mirch::page_size() as u64;
        let page_state =
            |paddr: u64| mirch::physical_mem().page_states.get((paddr / page_size) as usize).copied();
        match page_state(paddr) {
            Some(PageState::Untyped) => {
                if paddr % page_size != 0 {
                    throw_unsup_format!(
                        "KMiri: the allocator handed out the block {addr:#x}..{end:#x} on untyped pages, which does not start on a page boundary"
                    );
                }
                // A zero-sized block still lies on its first page.
                let paddr_end = (paddr + size).max(paddr + 1);
                if let Some(bad) = (paddr..paddr_end)
                    .step_by(page_size as usize)
                    .find(|&page| page_state(page) != Some(PageState::Untyped))
                {
                    throw_unsup_format!(
                        "KMiri: the allocator handed out the block {addr:#x}..{end:#x}, which covers the page at physical address {bad:#x}, which is not an allocated untyped page"
                    );
                }
            }
            _ =>
                throw_unsup_format!(
                    "KMiri: the allocator handed out the block {addr:#x}..{end:#x}, which is not on allocated untyped pages"
                ),
        }
        // Nothing else may live there, e.g. a CPU-local variable or a
        // page-table entry.
        let global_state = ecx.machine.alloc_addresses.borrow();
        let map = &global_state.int_to_ptr_map;
        let pos = map.partition_point(|&(base, _)| base < (paddr + size).max(paddr + 1));
        if pos > 0 {
            let (base, id) = map[pos - 1];
            if base + ecx.get_alloc_info(id).size.bytes().max(1) > paddr {
                throw_unsup_format!(
                    "KMiri: the allocator handed out the block {addr:#x}..{end:#x}, which overlaps a live allocation at physical address {base:#x}"
                );
            }
        }
        interp_ok(())
    }

    /// A fresh, uninitialized allocation for an object of `size` bytes at `paddr`.
    fn new_object_allocation(
        &self,
        paddr: u64,
        size: u64,
        align: u64,
    ) -> Allocation<Provenance, (), MiriAllocBytes> {
        let ecx = self.eval_context_ref();
        let mut allocation = mirch::create_allocation_at(
            paddr as usize,
            Layout::from_size_align(size as usize, align as usize).unwrap(),
            ecx.machine.get_default_alloc_params(),
        );
        allocation.write_uninit(ecx, alloc_range(Size::ZERO, Size::from_bytes(size)));
        allocation
    }

    /// Adds `allocation` as the live object at `paddr` and returns a pointer to it.
    fn insert_object(
        &mut self,
        addr: u64,
        paddr: u64,
        size: u64,
        allocation: Allocation<Provenance, (), MiriAllocBytes>,
    ) -> Pointer {
        let this = self.eval_context_mut();
        let alloc_id =
            this.insert_kernel_allocation(paddr as usize, paddr as usize, allocation, None);
        {
            let mut global_state = this.machine.alloc_addresses.borrow_mut();
            global_state.objects.insert(paddr, (size, alloc_id));
            global_state.object_addrs.insert(alloc_id, addr);
        }
        let tag = this.object_root_tag(alloc_id);
        Pointer::new(Some(Provenance::Concrete { alloc_id, tag }), Size::from_bytes(addr))
    }

    /// The frames of the physical range `start..end` go back to the page allocator: no mapped
    /// block (`vmap.rs`) may hold one.
    fn no_mapped_block_on(&self, start: u64, end: u64) -> InterpResult<'tcx> {
        let global_state = self.eval_context_ref().machine.alloc_addresses.borrow();
        if let Some((frame, addr)) = global_state.vmap_frame_in(start, end)
            && global_state.vmap_at(addr).is_some()
        {
            throw_machine_rule!(
                Frame,
                "the frame at physical address {frame:#x} goes back to the page allocator while the live pool at {addr:#x} maps it"
            );
        }
        interp_ok(())
    }

    /// The root tag of `alloc_id`.
    fn object_root_tag(&self, alloc_id: AllocId) -> BorTag {
        let ecx = self.eval_context_ref();
        match &ecx.machine.borrow_tracker {
            Some(borrow_tracker) =>
                borrow_tracker.borrow_mut().root_ptr_tag(alloc_id, &ecx.machine),
            None => BorTag::default(),
        }
    }

    /// Removes the live object that `ptr` starts, or reports why there is none.
    fn take_live_object(
        &mut self,
        ptr: Pointer,
        what: &str,
    ) -> InterpResult<'tcx, (u64, u64, AllocId)> {
        let this = self.eval_context_mut();
        let addr = ptr.addr().bytes();
        let paddr = this.object_paddr(addr)?;
        let found = this.machine.alloc_addresses.borrow().objects.get(&paddr).copied();
        let Some((size, alloc_id)) = found else {
            if let Some((base, size, _)) = this.live_object_at(paddr) {
                throw_ub_format!(
                    "{what} {addr:#x}, which is inside the object at physical address {base:#x}..{:#x} but not at its start",
                    base + size
                );
            }
            throw_ub_format!(
                "{what} {addr:#x}, which is not a live object: it was already freed, or never allocated"
            );
        };
        if let Some(Provenance::Concrete { alloc_id: ptr_id, .. }) = ptr.provenance
            && ptr_id != alloc_id
        {
            throw_ub_format!(
                "{what} the object at {addr:#x} through a pointer to an earlier object at that address, which was already freed"
            );
        }
        this.machine.alloc_addresses.borrow_mut().objects.remove(&paddr);
        interp_ok((paddr, size, alloc_id))
    }

    /// Ends the allocation of an object, through `ptr` if it points to it.
    fn free_object(&mut self, ptr: Pointer, alloc_id: AllocId, size: u64) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        this.machine.alloc_addresses.borrow_mut().object_addrs.remove(&alloc_id);
        // Free through the pointer the kernel passed, as Miri's own heap shims
        // do; without its provenance, through the root pointer.
        let ptr = match ptr.provenance {
            Some(Provenance::Concrete { .. }) => ptr,
            _ => {
                let tag = this.object_root_tag(alloc_id);
                Pointer::new(Some(Provenance::Concrete { alloc_id, tag }), ptr.addr())
            }
        };
        let align = this.get_alloc_info(alloc_id).align;
        this.deallocate_ptr(
            ptr,
            Some((Size::from_bytes(size), align)),
            MemoryKind::Machine(MiriMemoryKind::Kernel),
        )
    }

    /// Ends every live object that has a byte in the physical range `start..end`, as if it was
    /// freed. It may start before the range, or run over its end.
    fn end_objects_on(&mut self, start: u64, end: u64) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let ended: Vec<(u64, AllocId, u64)> = {
            let global_state = this.machine.alloc_addresses.borrow();
            global_state
                .objects
                .range(..end)
                .rev()
                // Objects do not overlap: none before the first one that ends
                // before `start` reaches the range.
                .take_while(|(base, (len, _))| **base + (*len).max(1) > start)
                .map(|(&base, &(len, id))| (base, id, len))
                .collect()
        };
        for (base, alloc_id, len) in ended {
            let addr = {
                let mut global_state = this.machine.alloc_addresses.borrow_mut();
                global_state.objects.remove(&base);
                global_state.object_addrs[&alloc_id]
            };
            // What of it is outside the range lies in memory that lives on: that is as it
            // is after `kern_miri_object_died`.
            for (from, to) in [(base, start), (end, base + len)] {
                if from < to {
                    this.end_threads_on_stack(addr + (from - base)..addr + (to - base))?;
                    this.mark_pool_uninit(from, to - from)?;
                }
            }
            this.free_object(Pointer::new(None, Size::from_bytes(addr)), alloc_id, len)?;
        }
        interp_ok(())
    }

    /// Copies the initialization state and provenance of the object `alloc_id`
    /// of `size` bytes at `paddr` onto the pool bytes under it (the bytes
    /// themselves are shared).
    fn show_object_in_pool(
        &mut self,
        paddr: u64,
        size: u64,
        alloc_id: AllocId,
    ) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let Some(pool_id) = this.pool_alloc_at(paddr) else {
            return interp_ok(());
        };
        let base = this.machine.alloc_addresses.borrow().base_paddr[&pool_id];
        let (init, provenance) = {
            let ecx = &*this;
            let object = ecx.get_alloc_raw(alloc_id)?;
            let range = alloc_range(Size::ZERO, Size::from_bytes(size));
            (object.init_mask().prepare_copy(range), object.provenance_prepare_copy(range, ecx))
        };
        let (pool, _) = this.get_alloc_raw_mut(pool_id)?;
        let range = alloc_range(Size::from_bytes(paddr - base), Size::from_bytes(size));
        pool.init_mask_apply_copy(init, range, 1);
        pool.provenance_apply_copy(provenance, range, 1);
        interp_ok(())
    }

    /// Marks `size` pool bytes at `paddr` as uninitialized.
    fn mark_pool_uninit(&mut self, paddr: u64, size: u64) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let Some(pool_id) = this.pool_alloc_at(paddr) else {
            return interp_ok(());
        };
        let base = this.machine.alloc_addresses.borrow().base_paddr[&pool_id];
        let tcx = this.tcx.tcx;
        let (pool, _) = this.get_alloc_raw_mut(pool_id)?;
        pool.write_uninit(
            &tcx,
            alloc_range(Size::from_bytes(paddr - base), Size::from_bytes(size)),
        );
        interp_ok(())
    }

    /// The memory `range` is freed or reused: every thread whose stack lies
    /// there ends, the calls of its frames end as if they returned (their
    /// protectors are released), and its locals are freed. A thread running on
    /// a CPU cannot lose its stack. Such a thread never finishes: joining it is
    /// not supported.
    fn end_threads_on_stack(&mut self, range: Range<u64>) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        if range.is_empty() {
            return interp_ok(());
        }
        for id in this.machine.threads.threads_with_stack_in(range.clone()) {
            this.end_thread_on_stack(id, "memory", range.clone())?;
        }
        interp_ok(())
    }

    /// Notes the page frames that hold the stack `range` of the new kernel
    /// thread `id`, for [`Self::end_threads_on_frames`]. A kernel may unmap a
    /// stack before it frees the frames, so they could not be found then.
    fn note_stack_frames(&mut self, id: ThreadId, range: Range<u64>) {
        let this = self.eval_context_mut();
        let page = mirch::page_size() as u64;
        let first = ThreadId::new_unchecked(0);
        let mut vaddr = range.start - range.start % page;
        while vaddr < range.end {
            let v = vaddr as usize;
            let linear = || {
                mirch::try_kernel_code_vaddr_to_paddr(v)
                    .or_else(|| mirch::try_boot_pt_vaddr_to_paddr(v))
            };
            // Not through the TLB: the CPU accesses nothing here.
            let paddr = match mirch::physical_mem().page_table() {
                Some(table) => table.page_walk(v).or_else(linear),
                None => Some(linear().unwrap_or(v)),
            };
            vaddr += page;
            let Some(paddr) = paddr else { continue };
            let frame = paddr as u64 - paddr as u64 % page;
            // Threads noted on the frame earlier that have ended are forgotten.
            let ended: Vec<(u64, ThreadId)> = this
                .machine
                .stack_frames
                .range((frame, first)..(frame + 1, first))
                .filter(|(_, id)| this.machine.threads.thread_ref(*id).is_terminated())
                .copied()
                .collect();
            for entry in ended {
                this.machine.stack_frames.remove(&entry);
            }
            this.machine.stack_frames.insert((frame, id));
        }
    }

    /// The page frames of `start..end` are freed: every thread whose stack lies
    /// on them ends, as in [`Self::end_threads_on_stack`].
    fn end_threads_on_frames(&mut self, start: u64, end: u64) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let first = ThreadId::new_unchecked(0);
        let noted: Vec<(u64, ThreadId)> =
            this.machine.stack_frames.range((start, first)..(end, first)).copied().collect();
        for (frame, id) in noted {
            this.machine.stack_frames.remove(&(frame, id));
            if !this.machine.threads.thread_ref(id).is_terminated() {
                this.end_thread_on_stack(id, "physical memory", start..end)?;
            }
        }
        interp_ok(())
    }

    /// Ends thread `id`: its stack lies in the `what` at `range`, which is
    /// freed or reused. The stack may no longer be mapped, so the locals are
    /// freed by their allocations, not through their addresses.
    fn end_thread_on_stack(
        &mut self,
        id: ThreadId,
        what: &str,
        range: Range<u64>,
    ) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        if this.machine.threads.is_running_on_cpu(id) {
            throw_ub_format!(
                "the {what} {:#x}..{:#x} holds the stack of a thread running on a CPU, and is freed or reused: the thread goes on to use its locals there, which are freed",
                range.start,
                range.end
            );
        }
        let (frames, locals) = this.machine.threads.end_thread_without_stack(id);
        this.machine.stackless_threads.insert(id);
        // Its reallocations never end; nobody else may use their objects.
        let reallocating: Vec<AllocId> = this
            .machine
            .alloc_addresses
            .borrow()
            .suspended_objects
            .iter()
            .filter(|o| o.thread == id)
            .map(|o| o.alloc_id)
            .collect();
        for alloc_id in reallocating {
            this.end_suspended_object(alloc_id)?;
        }
        this.machine.alloc_addresses.borrow_mut().suspended_objects.retain(|o| o.thread != id);
        if this.machine.borrow_tracker.is_some() {
            for frame in frames.iter().rev() {
                this.on_stack_pop(frame)?;
            }
        }
        for (vaddr, alloc_id) in locals {
            if !this.is_alloc_live(alloc_id) {
                continue;
            }
            let tag = this.object_root_tag(alloc_id);
            this.machine.ended_thread_local.set(Some(alloc_id));
            let freed = this.deallocate_ptr(
                Pointer::new(Some(Provenance::Concrete { alloc_id, tag }), Size::from_bytes(vaddr)),
                None,
                MemoryKind::Stack,
            );
            this.machine.ended_thread_local.set(None);
            freed?;
        }
        interp_ok(())
    }
}

/// An access to `offset..offset + size` of the allocation `alloc_id`: when
/// that is a block of which parts went back to the allocator
/// (`kern_miri_pool_died`), all of the range must still be live.
pub(crate) fn check_split_pool_access<'tcx>(
    machine: &MiriMachine<'tcx>,
    alloc_id: AllocId,
    addr: u64,
    offset: u64,
    size: u64,
) -> InterpResult<'tcx> {
    let global_state = machine.alloc_addresses.borrow();
    if !global_state.split_pools.contains(&alloc_id) {
        return interp_ok(());
    }
    let start = global_state.base_paddr[&alloc_id] + offset;
    let end = start + size;
    let mut covered = start;
    while covered < end {
        match global_state.dyn_pools.range(..=covered).next_back() {
            Some((&base, &(len, id, _))) if id == alloc_id && covered - base < len =>
                covered = base + len,
            _ =>
                throw_ub_format!(
                    "accessing {size} bytes at {addr:#x}: the page allocator took the memory at {:#x} back (use-after-free)",
                    addr + (covered - start)
                ),
        }
    }
    interp_ok(())
}
