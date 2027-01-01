//! Blocks that are contiguous in the kernel's virtual address space but not
//! in physical memory.
//!
//! A kernel maps frames that are scattered in physical memory at consecutive
//! virtual addresses, and uses the range as one block (the `vmalloc` of Linux
//! and DragonOS, the heap of Redox). It says so as of any block, with
//! `kern_miri_pool_born(ptr, size, align)` after it mapped the frames and
//! `kern_miri_pool_died(ptr, size)` before it unmaps them (`kernel_object.rs`).
//! KMiri walks the page table for the frames. If they follow each other and
//! belong to no block yet, the block lies in physical memory as it is. Else it
//! is a *mapped block*, one allocation of `size` bytes based at `ptr`. It
//! keeps what the frames held: the bytes, their initialization state and the
//! provenance of the pointers in them, which it takes from the allocations the
//! frames belong to (a block of the page allocator). When it ends, what it
//! held goes back to them.
//!
//! So a frame can be in two blocks, at two virtual addresses: that of the page
//! allocator, which handed it out, and the mapped one. Two blocks at the same
//! virtual address are reported: an allocator handed out the same memory twice.
//!
//! While the mapped block lives, an access through its range or through another
//! mapping of one of its frames (the kernel's linear mapping) is to it, at the
//! offset of that byte in it, as the hardware would reach the same byte. An
//! access through another mapping that runs from one frame into a frame that
//! does not follow it in the block finds no allocation: the bytes it reaches
//! are not the block's next ones.
//!
//! The bytes are not copied: the host maps the frames of its simulated
//! physical memory a second time, one after the other, and the allocation
//! owns that mapping. So a device that writes a frame by physical address
//! (DMA) and the kernel that reads it through the block see the same bytes.
//! A host that cannot do this (the physical memory is no shared file, see
//! `PhysicalMemory::map_buffer`) reports the block as unsupported.
//!
//! A mapped block may be the memory of another allocator, as any block:
//! `kern_miri_object_born` hands out objects in it, each an allocation of its
//! own, also across the boundary of two frames.
//!
//! A heap that is full maps more frames behind its end and announces them as a
//! further block (Redox does). Blocks are what is announced at once; whether a byte
//! belongs to one is what counts for an object, so an object can lie across the end
//! of a block and the start of the next one. It then has a host mapping of its own, of
//! the pages it lies on, and is noted in each of the blocks. If one of them lies in
//! physical memory as it is, that one is a mapped block for as long as there is such
//! an object (`join_plain_block`).
//!
//! Reported: a range whose pages are not all mapped, a frame that already
//! belongs to a mapped block, a page table that maps the range to other frames
//! by the time the block ends, and a frame that goes back to the page
//! allocator while a mapped block holds it. Not supported: giving a part of a
//! mapped block back, reallocating an object in one
//! (`kern_miri_object_realloc_begin`), and the stack of a thread in one.
//!
//! # User views
//!
//! A kernel also uses the user range of an address space as one block: it
//! makes a reference to a buffer of a system call (`&[u8]` over the user
//! address and length it was given), and a buffer longer than what is left of
//! its first page runs over frames that need not follow each other either.
//! The user program owns that memory, so no allocator of the kernel announces
//! it. KMiri makes the block itself, as a mapped block over the frames of the
//! pages it spans (a *user view*), when an access or a reference through an
//! address with no provenance (cast from an integer) runs over a page
//! boundary, and every page it spans is mapped for user mode in the page
//! table that is current. A later such access inside the view's range is to
//! the view as well. A user view belongs to the address space of that page
//! table: an address of another address space does not find it.
//!
//! Pages whose frames already follow each other in one allocation (a block of
//! the page allocator) get no view: the access is checked in that allocation.
//!
//! A user view ends when the kernel returns to user mode in its address space
//! (`kern_miri_user_step`): from then on the program can unmap or remap the
//! memory, so a reference of the kernel cannot rely on it any more, and a later
//! use of one is a use-after-free. KMiri does not see the kernel's tasks: a
//! return to user mode of any task of the address space ends its views, which
//! is right while one task runs the user program (the user script of
//! `kmiri_user` is one sequence of steps). It also ends when one of its frames goes
//! back to the page allocator, or when that hands one out. While it lives, an
//! access through it to a page
//! that the page table no longer maps to the frame the view holds (the kernel
//! remapped the page, or another address space is current), and an access to
//! one of its frames through a pointer made before the view (whose allocation
//! no longer holds what the frame holds), are not supported: KMiri reports
//! them. Where a view cannot be made (a frame belongs to another view, holds
//! an object of a kernel allocator, is mapped twice, or the range is longer
//! than `MAX_USER_VIEW_PAGES`), KMiri says why on stderr and the access goes
//! on as without one.

use std::collections::BTreeMap;

use rustc_abi::{Align, Size};
use rustc_middle::mir::interpret::alloc_range;
use rustc_middle::ty::Mutability;

use super::expose_tag;
use crate::concurrency::{AllocDataRaceHandler, GlobalDataRaceHandler, VClock, data_race};
use crate::*;

/// The memory of a user view was there before it and is there after it. That the view
/// is made, or ends, is no write that an access of another CPU to these bytes races with.
/// The accesses themselves are kept where races on them are checked: those to a pool come
/// along when the view is made, and go back to the pool when it ends (`move_accesses_in`).
fn view_is_no_access(extra: &mut AllocExtra<'_>, size: u64) {
    if let AllocDataRaceHandler::Vclocks(clocks, _) = &mut extra.data_race {
        *clocks = data_race::AllocState::new_allocation_made_at(
            Size::from_bytes(size),
            data_race::MadeAt::before_all(),
        );
    }
}

/// A mapped block or a user view (live, or dead and not yet freed).
#[derive(Debug, Clone)]
pub struct Vmap {
    /// The kernel virtual address of its first byte.
    pub addr: u64,
    pub size: u64,
    /// The frame of each of its pages, by page.
    pub frames: Vec<u64>,
    /// The host mapping that holds its bytes (`mirch::map_frames`), and its
    /// number of pages. `None` for a block that lies in physical memory as it is, and
    /// is a mapped block only while an object lies across its end
    /// (`join_plain_block`).
    pub host: Option<(usize, usize)>,
    /// For a user view: the root of the page table of its address space.
    pub root: Option<u64>,
    /// The live objects that the allocator of the block handed out, by virtual
    /// address: size and allocation. One that lies across the end of the block
    /// is in the next block as well.
    pub objects: BTreeMap<u64, (u64, AllocId)>,
}

/// An object in a mapped block (live, or dead and not yet freed).
#[derive(Debug, Clone)]
pub struct MappedObject {
    pub addr: u64,
    /// The host mapping of its pages, and their number, if it lies across the end of
    /// a block. Else its bytes are those of its block.
    pub host: Option<(usize, usize)>,
}

impl Vmap {
    /// The live objects that lie across an end of the block: address, size and
    /// allocation.
    fn objects_across(&self) -> Vec<(u64, u64, AllocId)> {
        // They do not overlap, so only the first and the last one can.
        self.objects
            .iter()
            .take(1)
            .chain(self.objects.iter().next_back())
            .map(|(&addr, &(size, id))| (addr, size, id))
            .filter(|&(addr, size, _)| addr < self.addr || addr + size > self.addr + self.size)
            .collect::<rustc_data_structures::fx::FxIndexSet<_>>()
            .into_iter()
            .collect()
    }
}

/// The most pages a user view spans.
pub const MAX_USER_VIEW_PAGES: u64 = 1024;

impl super::GlobalStateInner {
    /// The live mapped block whose range holds `vaddr`.
    pub fn vmap_at(&self, vaddr: u64) -> Option<AllocId> {
        let (&base, &(size, id)) = self.vmaps.range(..=vaddr).next_back()?;
        (vaddr - base < size).then_some(id)
    }

    /// The live allocation at `vaddr` in the range of the mapped block or user view
    /// `id`: the object there, unless an access of `size` bytes from its start reaches
    /// past its end, or else the block itself (as `pool_for_access_past_object`).
    pub fn vmap_object_or(&self, id: AllocId, vaddr: u64, size: i64) -> AllocId {
        let block = &self.vmap_objects[&id];
        match block.objects.range(..=vaddr).next_back() {
            Some((&base, &(len, object)))
                if vaddr - base < len || base == vaddr && size <= 0 && len == 0 =>
                if base == vaddr
                    && size > 0
                    && size as u64 > len
                    && vaddr + size as u64 <= block.addr + block.size
                {
                    id
                } else {
                    object
                },
            _ => id,
        }
    }

    /// The physical address of byte `offset` of the allocation `alloc_id`, if that
    /// is a mapped block, a user view or an object in one.
    pub fn vmap_paddr(&self, alloc_id: AllocId, offset: u64) -> Option<u64> {
        let (id, offset) = match self.mapped_objects.get(&alloc_id) {
            Some(object) => {
                let at = object.addr + offset;
                let id = self.vmap_at(at)?;
                (id, at - self.vmap_objects[&id].addr)
            }
            None => (alloc_id, offset),
        };
        let page = mirch::page_size() as u64;
        Some(self.vmap_objects.get(&id)?.frames[(offset / page) as usize] + offset % page)
    }

    /// The live mapped blocks that the range `start..end` lies in, in order: address, size
    /// and allocation. For an empty range, the one that holds `start`.
    pub fn mapped_blocks_in(&self, start: u64, end: u64) -> Vec<(u64, u64, AllocId)> {
        let mut blocks: Vec<_> = self
            .vmaps
            .range(..end.max(start + 1))
            .rev()
            .take_while(|&(&base, &(size, _))| base + size > start)
            .map(|(&base, &(size, id))| (base, size, id))
            .collect();
        blocks.reverse();
        blocks
    }

    /// Whether `frame` is of a block that `join_plain_block` made a mapped block.
    pub fn is_joined_frame(&self, frame: u64) -> bool {
        self.vmap_frames
            .get(&frame)
            .is_some_and(|(id, _)| self.vmap_objects[id].host.is_none())
    }

    /// The live user view of the address space with the page table at `root`
    /// whose range holds `vaddr`: its base, size and allocation.
    pub fn user_view_at(&self, root: u64, vaddr: u64) -> Option<(u64, u64, AllocId)> {
        let (&(r, base), &(size, id)) = self.user_views.range(..=(root, vaddr)).next_back()?;
        (r == root && vaddr - base < size).then_some((base, size, id))
    }

    /// The live mapped block or user view that holds the frame of `paddr`, and the offset of
    /// that byte in it.
    pub fn vmap_frame_at(&self, paddr: u64) -> Option<(AllocId, u64)> {
        if self.vmap_frames.is_empty() {
            return None;
        }
        let page = mirch::page_size() as u64;
        let &(id, off) = self.vmap_frames.get(&(paddr - paddr % page))?;
        Some((id, off + paddr % page))
    }

    /// The offset in the mapped block, user view or object in a mapped block `alloc_id` that an access at `vaddr`
    /// (translated to `paddr`, if mapped) is at.
    pub fn vmap_offset(&self, alloc_id: AllocId, vaddr: u64, paddr: Option<u64>) -> Option<u64> {
        if let Some(object) = self.mapped_objects.get(&alloc_id) {
            // Through another mapping of the frames: where the block has that byte, if the
            // object is in the block.
            let at = match paddr.and_then(|paddr| self.vmap_frame_at(paddr)) {
                Some((id, off)) if self.vmap_at(vaddr).is_none() => {
                    let block = &self.vmap_objects[&id];
                    match block.objects.get(&object.addr) {
                        Some(&(_, live)) if live == alloc_id => block.addr + off,
                        _ => vaddr,
                    }
                }
                _ => vaddr,
            };
            return Some(at.wrapping_sub(object.addr));
        }
        let vmap = self.vmap_objects.get(&alloc_id)?;
        if vaddr.wrapping_sub(vmap.addr) <= vmap.size {
            return Some(vaddr - vmap.addr);
        }
        if let Some((id, off)) = paddr.and_then(|paddr| self.vmap_frame_at(paddr))
            && id == alloc_id
        {
            return Some(off);
        }
        Some(vaddr.wrapping_sub(vmap.addr))
    }

    /// Whether the `len` bytes at `offset` of the mapped block `alloc_id` lie in
    /// frames that follow each other in physical memory, so that an access
    /// through another mapping of the frames reaches exactly them.
    pub fn vmap_frames_follow(&self, alloc_id: AllocId, offset: u64, len: u64) -> bool {
        let page = mirch::page_size() as u64;
        let vmap = &self.vmap_objects[&alloc_id];
        let (first, last) = (offset / page, (offset + len.max(1) - 1) / page);
        (first..last).all(|i| {
            let (a, b) = (vmap.frames.get(i as usize), vmap.frames.get(i as usize + 1));
            matches!((a, b), (Some(&a), Some(&b)) if b == a + page)
        })
    }

    /// A frame among the pages of `start..end` that a live mapped block holds.
    /// The address of the user view that holds `frame`, if one does.
    pub fn user_view_of_frame(&self, frame: u64) -> Option<u64> {
        let &(id, _) = self.vmap_frames.get(&frame)?;
        let view = &self.vmap_objects[&id];
        view.root.map(|_| view.addr)
    }

    pub fn vmap_frame_in(&self, start: u64, end: u64) -> Option<(u64, u64)> {
        if self.vmap_frames.is_empty() {
            return None;
        }
        let page = mirch::page_size() as u64;
        let mut frame = start - start % page;
        while frame < end {
            if let Some(&(id, _)) = self.vmap_frames.get(&frame) {
                return Some((frame, self.vmap_objects[&id].addr));
            }
            frame += page;
        }
        None
    }
}

/// Where the bytes of a frame were before it went into a mapped block.
pub enum FrameHome {
    /// In this allocation (a pool), at this offset.
    Allocation(AllocId, Size),
    /// Raw bytes of an untyped page, with the page's initialization shadow.
    Raw,
}

impl<'tcx> EvalContextExt<'tcx> for crate::MiriInterpCx<'tcx> {}
pub trait EvalContextExt<'tcx>: crate::MiriInterpCxExt<'tcx> {
    /// The allocation that a frame's bytes belong to when no mapped block holds it.
    fn vmap_frame_home(&self, frame: u64) -> InterpResult<'tcx, FrameHome> {
        let this = self.eval_context_ref();
        let page = mirch::page_size() as u64;
        {
            let global_state = this.machine.alloc_addresses.borrow();
            if let Some((&base, &(size, _))) = global_state.objects.range(..frame + page).next_back()
                && base + size > frame
            {
                throw_machine_rule!(
                    Frame,
                    "the frame at physical address {frame:#x}, mapped a second time, holds a live object of a kernel allocator (at physical address {base:#x}..{:#x})",
                    base + size
                );
            }
        }
        if let Some((_, _, pool_id)) = this.dyn_pool_at(frame) {
            let block = this.machine.alloc_addresses.borrow().base_paddr[&pool_id];
            return interp_ok(FrameHome::Allocation(pool_id, Size::from_bytes(frame - block)));
        }
        interp_ok(FrameHome::Raw)
    }

    /// For `kern_miri_pool_born`: whether the `size` bytes at `addr` are a mapped
    /// block, one over frames that do not follow each other or that belong to
    /// a block at another address already.
    fn is_mapped_block(&self, addr: u64, size: u64) -> InterpResult<'tcx, bool> {
        let this = self.eval_context_ref();
        if !this.machine.is_page_table_enabled() {
            return interp_ok(false);
        }
        let Some(end) = addr.checked_add(size) else { return interp_ok(false) };
        let global_state = this.machine.alloc_addresses.borrow();
        if let Some((&base, &(len, _))) = global_state.vmaps.range(..end).next_back()
            && base + len > addr
        {
            throw_machine_rule!(
                Frame,
                "the allocator handed out the block {addr:#x}..{end:#x}, which overlaps the live pool at {base:#x}..{:#x}",
                base + len
            );
        }
        let page = mirch::page_size() as u64;
        let mut first = None;
        let mut mapped = false;
        for (i, vaddr) in (addr - addr % page..end).step_by(page as usize).enumerate() {
            let Some(frame) = this.mapped_frame(vaddr) else {
                if i == 0 {
                    // Reported as any block that is not in memory.
                    return interp_ok(false);
                }
                throw_machine_rule!(
                    Frame,
                    "the allocator handed out the block {addr:#x}..{end:#x}, which is not mapped at {vaddr:#x}"
                );
            };
            let first = *first.get_or_insert(frame);
            mapped |= frame != first + i as u64 * page
                || global_state.vmap_frame_in(frame, frame + 1).is_some()
                    && global_state.user_view_of_frame(frame).is_none();
            if let Some((&base, &(len, _, at))) = global_state.dyn_pools.range(..=frame).next_back()
                && frame - base < len
            {
                if at + (frame - base) == vaddr {
                    // The same memory at the same address: reported as any block.
                    return interp_ok(false);
                }
                mapped = true;
            }
        }
        interp_ok(mapped)
    }

    /// `kern_miri_pool_born` for a mapped block of `size` bytes at `addr`.
    fn kernel_mapped_block_born(&mut self, addr: u64, size: u64, align: u64) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let page = mirch::page_size() as u64;
        let end = addr + size;
        if addr % page != 0 || !align.is_power_of_two() || align > page {
            throw_unsup_format!(
                "KMiri: a block over frames that do not follow each other starts at a page boundary and is aligned to a page at most (the block {addr:#x}..{end:#x}, aligned to {align})"
            );
        }
        let pages = size.div_ceil(page);
        let mut frames = Vec::with_capacity(pages as usize);
        let mut homes = Vec::with_capacity(pages as usize);
        let mut seen = rustc_data_structures::fx::FxHashSet::default();
        for i in 0..pages {
            let vaddr = addr + i * page;
            let Some(frame) = this.mapped_frame(vaddr) else {
                throw_machine_rule!(
                    Frame,
                    "the allocator handed out the block {addr:#x}..{end:#x}, which is not mapped at {vaddr:#x}"
                );
            };
            if let Some(view) = this.machine.alloc_addresses.borrow().user_view_of_frame(frame) {
                throw_unsup_format!(
                    "KMiri: the block {addr:#x}..{end:#x} maps the frame at physical address {frame:#x}, which the user view at {view:#x} holds; KMiri does not keep the two in step"
                );
            }
            if let Some((_, other)) = this.machine.alloc_addresses.borrow().vmap_frame_in(frame, frame + 1) {
                throw_unsup_format!(
                    "KMiri: the block {addr:#x}..{end:#x} maps the frame at physical address {frame:#x}, which the live pool at {other:#x} maps too"
                );
            }
            if !seen.insert(frame) {
                throw_unsup_format!(
                    "KMiri: the block {addr:#x}..{end:#x} maps the frame at physical address {frame:#x} twice"
                );
            }
            let home = this.vmap_frame_home(frame)?;
            if matches!(home, FrameHome::Raw) {
                mirch::check_page_state(frame as usize, mirch::PageState::Untyped)?;
            }
            homes.push(home);
            frames.push(frame);
        }
        let alloc_id = this.new_vmap_object(addr, size, frames, &homes, None)?;
        // The block exists from now on, as any block. As its bytes, what atomic
        // stores to them released stays.
        let released = this.sync_clocks_in(alloc_id, 0, size)?;
        if let GlobalDataRaceHandler::Vclocks(data_race) = &this.machine.data_race {
            let now = data_race.active_thread_now(&this.machine.threads);
            let state = data_race::AllocState::new_allocation_made_at(Size::from_bytes(size), now);
            let (extra, _) = this.get_alloc_extra_mut(alloc_id)?;
            if let AllocDataRaceHandler::Vclocks(clocks, _) = &mut extra.data_race {
                *clocks = state;
            }
        }
        for (part, clock) in released {
            this.set_sync_clock_in(alloc_id, part, &clock)?;
        }
        interp_ok(())
    }

    /// Makes the allocation of `size` bytes at `addr` over
    /// `frames`, whose bytes were in `homes`, and registers it: a user view of
    /// the address space with the page table at `root`, or else a mapped block.
    fn new_vmap_object(
        &self,
        addr: u64,
        size: u64,
        frames: Vec<u64>,
        homes: &[FrameHome],
        root: Option<u64>,
    ) -> InterpResult<'tcx, AllocId> {
        let this = self.eval_context_ref();
        let page = mirch::page_size() as u64;
        let Some(host) = mirch::map_frames(&frames) else {
            throw_unsup_format!(
                "KMiri: the host cannot map the {} frames of the block at {addr:#x} next to each other (it needs Linux, a shared physical memory and pages of the guest's size)",
                frames.len()
            );
        };
        // SAFETY: `map_frames` mapped the pages at `host`; they stay mapped
        // until the allocation is gone (`end_vmap_object`).
        let bytes = unsafe { std::slice::from_raw_parts(host, size as usize) };
        let align = Align::from_bytes(page).unwrap();
        let mut allocation = Allocation::<Provenance, (), MiriAllocBytes>::from_bytes(
            std::borrow::Cow::Borrowed(bytes),
            align,
            Mutability::Mut,
            this.machine.get_default_alloc_params(),
        );
        // What the frames held comes along.
        for (i, (home, &frame)) in homes.iter().zip(&frames).enumerate() {
            let at = Size::from_bytes(i as u64 * page);
            let len = Size::from_bytes(page.min(size - i as u64 * page));
            match *home {
                FrameHome::Allocation(id, off) => {
                    let src = this.get_alloc_raw(id)?;
                    let range = alloc_range(off, len);
                    let init = src.init_mask().prepare_copy(range);
                    let provenance = src.provenance_prepare_copy(range, this);
                    allocation.init_mask_apply_copy(init, alloc_range(at, len), 1);
                    allocation.provenance_apply_copy(provenance, alloc_range(at, len), 1);
                }
                FrameHome::Raw =>
                    if let Some(mask) = mirch::physical_mem().init_masks.get(&(frame as usize)) {
                        let init = mask.init_mask().prepare_copy(alloc_range(Size::ZERO, len));
                        allocation.init_mask_apply_copy(init, alloc_range(at, len), 1);
                    },
            }
        }
        // So does what the last atomic stores to them released, and for a user view of a
        // pool every access to it.
        let mut released = Vec::new();
        let mut accessed = Vec::new();
        for (i, (home, &frame)) in homes.iter().zip(&frames).enumerate() {
            let at = i as u64 * page;
            let len = page.min(size - at);
            let (start, clocks) = match *home {
                FrameHome::Allocation(id, off) if root.is_some() => {
                    accessed.push((id, off.bytes(), at, len));
                    continue;
                }
                FrameHome::Allocation(id, off) =>
                    (off.bytes(), this.sync_clocks_in(id, off.bytes(), len)?),
                FrameHome::Raw =>
                    (frame, mirch::physical_mem().raw_clocks.within(frame..frame + len)),
            };
            for (part, clock) in clocks {
                released.push((at + (part.start - start)..at + (part.end - start), clock));
            }
        }
        let alloc_id = this.tcx.reserve_alloc_id();
        let kind = MemoryKind::Machine(MiriMemoryKind::Kernel);
        let mut extra =
            MiriMachine::init_allocation(this, alloc_id, kind, allocation.size(), allocation.align)
                .unwrap();
        if root.is_some() {
            view_is_no_access(&mut extra, size);
        }
        this.memory.alloc_map().insert(alloc_id, (kind, allocation.with_extra(extra)));
        {
            let mut global_state = this.machine.alloc_addresses.borrow_mut();
            // Not in `int_to_ptr_map`: the object is found by its virtual range
            // and by its frames.
            global_state.base_paddr.insert(alloc_id, frames[0]);
            global_state.exposed.insert(alloc_id);
            match root {
                Some(root) => global_state.user_views.insert((root, addr), (size, alloc_id)),
                None => global_state.vmaps.insert(addr, (size, alloc_id)),
            };
            for (i, &frame) in frames.iter().enumerate() {
                global_state.vmap_frames.insert(frame, (alloc_id, i as u64 * page));
            }
            global_state
                .vmap_objects
                .insert(alloc_id, Vmap { addr, size, host: Some((host as usize, frames.len())), frames, root, objects: Default::default() });
        }
        for (part, clock) in released {
            this.set_sync_clock_in(alloc_id, part, &clock)?;
        }
        for (id, off, at, len) in accessed {
            this.move_accesses_in(id, off, len, alloc_id, at)?;
        }
        expose_tag(addr as usize, alloc_id, this);
        interp_ok(alloc_id)
    }

    /// What atomic loads of the `len` bytes at `start` of the allocation `id` acquire.
    fn sync_clocks_in(
        &self,
        id: AllocId,
        start: u64,
        len: u64,
    ) -> InterpResult<'tcx, Vec<(std::ops::Range<u64>, VClock)>> {
        let this = self.eval_context_ref();
        let range = alloc_range(Size::from_bytes(start), Size::from_bytes(len));
        interp_ok(match this.get_alloc_extra(id)?.data_race.as_vclocks_ref() {
            Some(clocks) => clocks.sync_clocks(range),
            None => Vec::new(),
        })
    }

    /// The `len` bytes at `to_start` of the allocation `to` hold what was at `start` of the
    /// allocation `from`: the accesses that were made there count as made here.
    fn move_accesses_in(
        &self,
        from: AllocId,
        start: u64,
        len: u64,
        to: AllocId,
        to_start: u64,
    ) -> InterpResult<'tcx> {
        let this = self.eval_context_ref();
        let from = this.get_alloc_extra(from)?.data_race.as_vclocks_ref();
        let to = this.get_alloc_extra(to)?.data_race.as_vclocks_ref();
        if let (Some(from), Some(to)) = (from, to) {
            let [start, len, to_start] = [start, len, to_start].map(Size::from_bytes);
            from.move_accesses(start, len, to, to_start);
        }
        interp_ok(())
    }

    /// Atomic loads of `range` of the allocation `id` acquire `clock` from now on.
    fn set_sync_clock_in(
        &self,
        id: AllocId,
        range: std::ops::Range<u64>,
        clock: &VClock,
    ) -> InterpResult<'tcx> {
        let this = self.eval_context_ref();
        if let Some(clocks) = this.get_alloc_extra(id)?.data_race.as_vclocks_ref() {
            let len = Size::from_bytes(range.end - range.start);
            clocks.set_sync_clock(alloc_range(Size::from_bytes(range.start), len), clock);
        }
        interp_ok(())
    }

    /// `kern_miri_pool_died` for the mapped block `block..block + len`, as part of
    /// `addr..end`.
    fn kernel_mapped_block_died(&mut self, id: AllocId, addr: u64, end: u64) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let (base, len) = {
            let global_state = this.machine.alloc_addresses.borrow();
            let block = &global_state.vmap_objects[&id];
            (block.addr, block.size)
        };
        if base < addr || base + len > end {
            throw_unsup_format!(
                "KMiri: freeing {addr:#x}..{end:#x}, a part of the block {base:#x}..{:#x} over frames that do not follow each other",
                base + len
            );
        }
        this.check_still_mapped(id)?;
        // As with any block, what is in it ends with it.
        let objects: Vec<(u64, u64, AllocId)> = this.machine.alloc_addresses.borrow().vmap_objects
            [&id]
            .objects
            .iter()
            .map(|(&at, &(len, id))| (at, len, id))
            .collect();
        for (at, len, object) in objects {
            this.end_mapped_object(Pointer::new(None, Size::from_bytes(at)), at, len, object)?;
        }
        this.end_vmap_object(id)
    }

    /// The physical address in RAM that the page at `vaddr` is mapped to.
    fn mapped_frame(&self, vaddr: u64) -> Option<u64> {
        self.eval_context_ref()
            .kernel_vaddr_to_paddr(vaddr)
            .filter(|&frame| frame < mirch::total_mem_size() as u64)
    }

    /// Checks that the page table still maps the mapped block `id` to its frames.
    fn check_still_mapped(&self, id: AllocId) -> InterpResult<'tcx> {
        let this = self.eval_context_ref();
        let (addr, frames) = {
            let global_state = this.machine.alloc_addresses.borrow();
            let block = &global_state.vmap_objects[&id];
            (block.addr, block.frames.clone())
        };
        for (i, &frame) in frames.iter().enumerate() {
            let vaddr = addr + i as u64 * mirch::page_size() as u64;
            let now = this.mapped_frame(vaddr);
            if now != Some(frame) {
                throw_machine_rule!(
                    Frame,
                    "the page table changed under the live pool at {addr:#x}: {vaddr:#x} maps {} instead of the frame at physical address {frame:#x}",
                    now.map_or("nothing".to_string(), |p| format!("{p:#x}"))
                );
            }
        }
        interp_ok(())
    }

    /// The live mapped block whose range holds `addr`: its base and size.
    fn mapped_block_at(&self, addr: u64) -> Option<(u64, u64)> {
        let global_state = self.eval_context_ref().machine.alloc_addresses.borrow();
        let id = global_state.vmap_at(addr)?;
        let block = &global_state.vmap_objects[&id];
        Some((block.addr, block.size))
    }

    /// `kern_miri_object_born` in the mapped block that holds `addr`.
    fn mapped_object_born(
        &mut self,
        addr: u64,
        size: u64,
        align: u64,
    ) -> InterpResult<'tcx, Pointer> {
        let this = self.eval_context_mut();
        let end = addr.saturating_add(size);
        if !align.is_power_of_two() || align > mirch::page_size() as u64 {
            throw_unsup_format!(
                "KMiri: a kernel object with alignment {align}, which is not a power of two up to the size of a page, at {addr:#x} in a block over frames that do not follow each other"
            );
        }
        if addr % align != 0 {
            throw_ub_format!(
                "the allocator handed out the block {addr:#x}..{end:#x}, which is not aligned to {align} bytes"
            );
        }
        this.join_blocks(addr, end)?;
        let blocks = this.machine.alloc_addresses.borrow().mapped_blocks_in(addr, end);
        let mut covered = addr;
        for &(block, len, id) in &blocks {
            let global_state = this.machine.alloc_addresses.borrow();
            if let Some((&base, &(object_len, _))) =
                global_state.vmap_objects[&id].objects.range(..end.max(addr + 1)).next_back()
                && addr < base + object_len.max(1)
            {
                throw_ub_format!(
                    "the allocator handed out the block {addr:#x}..{end:#x}, which overlaps the live object at {base:#x}..{:#x}",
                    base + object_len
                );
            }
            if block <= covered {
                covered = block + len;
            }
        }
        if end > covered {
            throw_machine_rule!(
                Frame,
                "the allocator handed out the block {addr:#x}..{end:#x}, which is not inside the pool at {:#x}..{covered:#x}",
                blocks[0].0
            );
        }
        let page = mirch::page_size() as u64;
        let (host, own_host) = if let [(block, _, id)] = blocks[..] {
            let global_state = this.machine.alloc_addresses.borrow();
            let block_host = match global_state.vmap_objects[&id] {
                Vmap { host: Some((host, _)), .. } => host as u64,
                Vmap { ref frames, .. } => mirch::paddr_to_mem(frames[0] as usize) as u64,
            };
            (block_host + (addr - block), None)
        } else {
            let frames: Vec<u64> = {
                let global_state = this.machine.alloc_addresses.borrow();
                (addr - addr % page..end)
                    .step_by(page as usize)
                    .map(|at| {
                        let id = global_state.vmap_at(at).unwrap();
                        let block = &global_state.vmap_objects[&id];
                        block.frames[((at - block.addr) / page) as usize]
                    })
                    .collect()
            };
            let Some(host) = mirch::map_frames(&frames) else {
                throw_unsup_format!(
                    "KMiri: the host cannot map the {} frames of the object at {addr:#x} next to each other (it needs Linux, a shared physical memory and pages of the guest's size)",
                    frames.len()
                );
            };
            (host as u64 + addr % page, Some((host as usize, frames.len())))
        };
        // SAFETY: the bytes of the block from `addr` on, which stay mapped until the
        // block and with it the object ends, or the object's own mapping, which goes
        // with it (`end_mapped_object`).
        let bytes = unsafe { std::slice::from_raw_parts(host as *const u8, size as usize) };
        let mut allocation = Allocation::<Provenance, (), MiriAllocBytes>::from_bytes(
            std::borrow::Cow::Borrowed(bytes),
            Align::from_bytes(align).unwrap(),
            Mutability::Mut,
            this.machine.get_default_alloc_params(),
        );
        allocation.write_uninit(&*this, alloc_range(Size::ZERO, Size::from_bytes(size)));
        let alloc_id = this.tcx.reserve_alloc_id();
        let kind = MemoryKind::Machine(MiriMemoryKind::Kernel);
        let extra =
            MiriMachine::init_allocation(this, alloc_id, kind, allocation.size(), allocation.align)
                .unwrap();
        this.memory.alloc_map().insert(alloc_id, (kind, allocation.with_extra(extra)));
        {
            let mut global_state = this.machine.alloc_addresses.borrow_mut();
            // Not in `int_to_ptr_map`: found through its block.
            global_state.mapped_objects.insert(alloc_id, MappedObject { addr, host: own_host });
            let paddr = global_state.vmap_paddr(alloc_id, 0).unwrap_or(0);
            global_state.base_paddr.insert(alloc_id, paddr);
            global_state.exposed.insert(alloc_id);
            global_state.object_addrs.insert(alloc_id, addr);
            for (_, _, id) in blocks {
                let block = global_state.vmap_objects.get_mut(&id).unwrap();
                block.objects.insert(addr, (size, alloc_id));
            }
        }
        expose_tag(addr as usize, alloc_id, this);
        let tag = this.object_root_tag(alloc_id);
        interp_ok(Pointer::new(Some(Provenance::Concrete { alloc_id, tag }), Size::from_bytes(addr)))
    }

    /// The live object that `ptr` starts in the mapped block at `block`, to free it
    /// through `ptr`: its size and allocation.
    fn mapped_object_at(&self, block: u64, ptr: Pointer) -> InterpResult<'tcx, (u64, AllocId)> {
        let this = self.eval_context_ref();
        let addr = ptr.addr().bytes();
        let global_state = this.machine.alloc_addresses.borrow();
        let id = global_state.vmaps[&block].1;
        let objects = &global_state.vmap_objects[&id].objects;
        let Some(&(size, alloc_id)) = objects.get(&addr) else {
            if let Some((&base, &(size, _))) = objects.range(..=addr).next_back()
                && addr - base < size
            {
                throw_ub_format!(
                    "freeing {addr:#x}, which is inside the object at {base:#x}..{:#x} but not at its start",
                    base + size
                );
            }
            throw_ub_format!(
                "freeing {addr:#x}, which is not a live object: it was already freed, or never allocated"
            );
        };
        if let Some(Provenance::Concrete { alloc_id: ptr_id, .. }) = ptr.provenance
            && ptr_id != alloc_id
        {
            throw_ub_format!(
                "freeing the object at {addr:#x} through a pointer to an earlier object at that address, which was already freed"
            );
        }
        interp_ok((size, alloc_id))
    }

    /// Ends the object of `size` bytes at `addr` in mapped blocks, through `ptr` if it points
    /// to it. Its bytes in the blocks become uninitialized.
    fn end_mapped_object(
        &mut self,
        ptr: Pointer,
        addr: u64,
        size: u64,
        alloc_id: AllocId,
    ) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let tcx = this.tcx.tcx;
        let end = addr + size;
        let blocks = this.machine.alloc_addresses.borrow().mapped_blocks_in(addr, end);
        for &(block, len, id) in &blocks {
            {
                let mut global_state = this.machine.alloc_addresses.borrow_mut();
                global_state.vmap_objects.get_mut(&id).unwrap().objects.remove(&addr);
            }
            let (start, end) = (addr.max(block), end.min(block + len));
            let (allocation, _) = this.get_alloc_raw_mut(id)?;
            allocation.write_uninit(
                &tcx,
                alloc_range(Size::from_bytes(start - block), Size::from_bytes(end - start)),
            );
        }
        this.free_object(ptr, alloc_id, size)?;
        let own_host = {
            let mut global_state = this.machine.alloc_addresses.borrow_mut();
            global_state.mapped_objects.get_mut(&alloc_id).and_then(|object| object.host.take())
        };
        if let Some((host, pages)) = own_host {
            // SAFETY: `mapped_object_born` mapped them with `map_frames`, and the allocation
            // is gone.
            unsafe { mirch::unmap_frames(host as *mut u8, pages) };
            for (_, _, id) in blocks {
                this.unjoin_plain_block(id);
            }
        }
        interp_ok(())
    }

    /// The live block of `kern_miri_pool_born` that holds `vaddr` and lies in physical
    /// memory as it is, if `vaddr` is in the mapping it was announced in: its virtual and
    /// physical address, and its size.
    fn plain_block_at(&self, vaddr: u64) -> Option<(u64, u64, u64)> {
        let this = self.eval_context_ref();
        let paddr = this.kernel_vaddr_to_paddr(vaddr)?;
        let (base, size, _) = this.dyn_pool_at(paddr)?;
        let addr = this.machine.alloc_addresses.borrow().dyn_pools[&base].2;
        (addr + (paddr - base) == vaddr).then_some((addr, base, size))
    }

    /// For an object at `addr..end`: if it lies in several live blocks, one after the
    /// other, makes those that lie in physical memory as they are mapped blocks.
    fn join_blocks(&mut self, addr: u64, end: u64) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let mut plain = Vec::new();
        let mut at = addr;
        while at < end {
            at = if let Some((block, len)) = this.mapped_block_at(at) {
                block + len
            } else if let Some((block, paddr, len)) = this.plain_block_at(at) {
                plain.push(paddr);
                block + len
            } else {
                // Not all of it is in a block, which is reported.
                return interp_ok(());
            };
        }
        for paddr in plain {
            this.join_plain_block(paddr)?;
        }
        interp_ok(())
    }

    /// Makes the live block at `paddr`, which lies in physical memory as it is, a mapped
    /// block with the same allocation and the same objects.
    fn join_plain_block(&mut self, paddr: u64) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let page = mirch::page_size() as u64;
        let mut global_state = this.machine.alloc_addresses.borrow_mut();
        let global_state = &mut *global_state;
        let (size, alloc_id, addr) = global_state.dyn_pools[&paddr];
        let frames: Vec<u64> = (paddr..paddr + size).step_by(page as usize).collect();
        let objects: Vec<(u64, u64, AllocId)> = global_state
            .objects
            .range(paddr..paddr + size)
            .map(|(&base, &(len, id))| (base, len, id))
            .collect();
        // What an address in the block finds must be the block or one of its objects.
        let start = global_state.int_to_ptr_map.partition_point(|&(base, _)| base < paddr);
        let end = global_state.int_to_ptr_map.partition_point(|&(base, _)| base < paddr + size);
        let others = end - start != objects.len();
        if !paddr.is_multiple_of(page)
            || !addr.is_multiple_of(page)
            || !size.is_multiple_of(page)
            || global_state.split_pools.contains(&alloc_id)
            || frames.iter().any(|frame| global_state.vmap_frames.contains_key(frame))
            || global_state
                .suspended_objects
                .iter()
                .any(|object| object.is_in(paddr..paddr + size))
            || others
        {
            throw_unsup_format!(
                "KMiri: an object across the end of the block at {addr:#x}..{:#x}, which does not cover whole pages, went back in part, is mapped a second time, or holds a stack or an object that is being reallocated",
                addr + size
            );
        }
        global_state.dyn_pools.remove(&paddr);
        for (i, &frame) in frames.iter().enumerate() {
            global_state.vmap_frames.insert(frame, (alloc_id, i as u64 * page));
        }
        let mut mapped = BTreeMap::new();
        for (base, len, id) in objects {
            let object_addr = addr + (base - paddr);
            global_state.objects.remove(&base);
            global_state.unmap_addr(base, id);
            global_state.mapped_objects.insert(id, MappedObject { addr: object_addr, host: None });
            mapped.insert(object_addr, (len, id));
        }
        global_state.vmaps.insert(addr, (size, alloc_id));
        global_state
            .vmap_objects
            .insert(alloc_id, Vmap { addr, size, frames, host: None, root: None, objects: mapped });
        interp_ok(())
    }

    /// Undoes `join_plain_block` for the block `id`, if it was, and no object lies across
    /// its ends any more.
    fn unjoin_plain_block(&mut self, id: AllocId) {
        let this = self.eval_context_mut();
        let mut global_state = this.machine.alloc_addresses.borrow_mut();
        let global_state = &mut *global_state;
        let Some(block) = global_state.vmap_objects.get(&id) else { return };
        if block.host.is_some() || !block.objects_across().is_empty() {
            return;
        }
        let block = global_state.vmap_objects.remove(&id).unwrap();
        let paddr = block.frames[0];
        global_state.vmaps.remove(&block.addr);
        for frame in &block.frames {
            global_state.vmap_frames.remove(frame);
        }
        global_state.dyn_pools.insert(paddr, (block.size, id, block.addr));
        for (addr, (len, object)) in block.objects {
            let base = paddr + (addr - block.addr);
            global_state.mapped_objects.remove(&object);
            global_state.set_exposed_kernel_padd(object, base as usize);
            global_state.objects.insert(base, (len, object));
        }
    }

    /// Ends the objects that lie across an end of the mapped block `id`.
    fn end_objects_across(&mut self, id: AllocId) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let objects = this.machine.alloc_addresses.borrow().vmap_objects[&id].objects_across();
        for (addr, size, object) in objects {
            this.end_mapped_object(Pointer::new(None, Size::from_bytes(addr)), addr, size, object)?;
        }
        interp_ok(())
    }

    /// The frames of the physical range `start..end` go back to the page allocator. As with
    /// any block that lies in physical memory as it is, what is there ends with them.
    fn unjoin_blocks_on(&mut self, start: u64, end: u64) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let page = mirch::page_size() as u64;
        for frame in (start..end).step_by(page as usize) {
            let global_state = this.machine.alloc_addresses.borrow();
            if global_state.is_joined_frame(frame) {
                let id = global_state.vmap_frames[&frame].0;
                drop(global_state);
                this.end_objects_across(id)?;
            }
        }
        interp_ok(())
    }

    /// Ends the live mapped block or user view `alloc_id`: what it holds goes back to its
    /// frames, and its allocation is freed.
    fn end_vmap_object(&mut self, alloc_id: AllocId) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let page = mirch::page_size() as u64;
        let vmap = this.machine.alloc_addresses.borrow().vmap_objects[&alloc_id].clone();
        let (addr, size) = (vmap.addr, vmap.size);
        // What the object held goes back to the frames.
        for (i, &frame) in vmap.frames.iter().enumerate() {
            let at = Size::from_bytes(i as u64 * page);
            let len = Size::from_bytes(page.min(size - i as u64 * page));
            let (init, provenance) = {
                let object = this.get_alloc_raw(alloc_id)?;
                let range = alloc_range(at, len);
                (object.init_mask().prepare_copy(range), object.provenance_prepare_copy(range, this))
            };
            // And what the last atomic stores to it released.
            let clocks = this.sync_clocks_in(alloc_id, at.bytes(), len.bytes())?;
            let back = |part: std::ops::Range<u64>, start: u64| {
                start + (part.start - at.bytes())..start + (part.end - at.bytes())
            };
            match this.vmap_frame_home(frame)? {
                FrameHome::Allocation(id, off) => {
                    let (dst, _) = this.get_alloc_raw_mut(id)?;
                    dst.init_mask_apply_copy(init, alloc_range(off, len), 1);
                    dst.provenance_apply_copy(provenance, alloc_range(off, len), 1);
                    let all = alloc_range(off, len);
                    // The stores to the frames from before are not the last ones any more.
                    if let Some(buffers) = this.get_alloc_extra(id)?.data_race.as_weak_memory_ref()
                    {
                        buffers.forget(all);
                    }
                    if vmap.root.is_some() {
                        // The pool goes on, and later accesses to it, or its end, can race
                        // with those that were made through the view. Those that the pool
                        // had when the view was made are among them. Not among them is a
                        // reference that was made since then from an older pointer to the
                        // pool: `check_user_view_access` stops accesses through such a
                        // pointer, but not a retag alone, and a race with it is missed.
                        this.move_accesses_in(alloc_id, at.bytes(), len.bytes(), id, off.bytes())?;
                    } else {
                        let bytes = all.start.bytes()..all.end().bytes();
                        this.set_sync_clock_in(id, bytes, &VClock::default())?;
                        for (part, clock) in clocks {
                            this.set_sync_clock_in(id, back(part, off.bytes()), &clock)?;
                        }
                    }
                }
                FrameHome::Raw => {
                    let mem = mirch::physical_mem_mut();
                    if let Some(mask) = mem.init_masks.get_mut(&(frame as usize)) {
                        mask.init_mask_apply_copy(init, alloc_range(Size::ZERO, len), 1);
                    }
                    mem.raw_clocks.clear(frame..frame + len.bytes());
                    for (part, clock) in clocks {
                        mem.raw_clocks.set(back(part, frame), clock);
                    }
                }
            }
        }
        {
            let mut global_state = this.machine.alloc_addresses.borrow_mut();
            match vmap.root {
                Some(root) => global_state.user_views.remove(&(root, addr)),
                None => global_state.vmaps.remove(&addr),
            };
            for frame in &vmap.frames {
                global_state.vmap_frames.remove(frame);
            }
        }
        if vmap.root.is_some() {
            view_is_no_access(this.get_alloc_extra_mut(alloc_id)?.0, size);
        }
        let tag = this.object_root_tag(alloc_id);
        this.deallocate_ptr(
            Pointer::new(Some(Provenance::Concrete { alloc_id, tag }), Size::from_bytes(addr)),
            Some((Size::from_bytes(size), Align::from_bytes(page).unwrap())),
            MemoryKind::Machine(MiriMemoryKind::Kernel),
        )?;
        // The allocation is gone, and with it every use of its bytes.
        if let Some((host, pages)) = vmap.host {
            // SAFETY: `new_vmap_object` mapped them with `map_frames`.
            unsafe { mirch::unmap_frames(host as *mut u8, pages) };
        }
        interp_ok(())
    }

    /// The user view that an access of `size` bytes at `vaddr`, which runs
    /// over a page boundary, goes to: the live one of the current address
    /// space whose range holds it, or else one made now. `None` if the pages
    /// are not all mapped for user mode, or no view can be made.
    fn user_view_for(&self, vaddr: u64, size: u64) -> Option<AllocId> {
        let this = self.eval_context_ref();
        let page = mirch::page_size() as u64;
        let pt = mirch::physical_mem().page_table()?;
        let root = pt.root_paddr() as u64;
        pt.user_walk(vaddr as usize, false).ok()?;
        let end = vaddr.checked_add(size)?;
        if let Some((base, len, id)) =
            this.machine.alloc_addresses.borrow().user_view_at(root, vaddr)
            && end <= base + len
        {
            return Some(id);
        }
        let start = vaddr - vaddr % page;
        let pages = (end - start).div_ceil(page);
        let refuse = |why: String| {
            eprintln!(
                "[kmiri] no user view for the {size} bytes at {vaddr:#x}: {why}; the access goes on as without one"
            );
            None
        };
        if pages > MAX_USER_VIEW_PAGES {
            return refuse(format!("they span more than {MAX_USER_VIEW_PAGES} pages"));
        }
        let mut frames = Vec::with_capacity(pages as usize);
        let mut homes = Vec::with_capacity(pages as usize);
        for i in 0..pages {
            let v = (start + i * page) as usize;
            // A page that is not mapped for user mode: the access is not to
            // user memory as a whole, and is checked as without a view.
            pt.user_walk(v, false).ok()?;
            let frame = mirch::cpu_page_walk(pt, v)? as u64;
            if !mirch::is_ram_paddr(frame as usize) {
                return None;
            }
            if let Some((_, other)) = this.machine.alloc_addresses.borrow().vmap_frame_in(frame, frame + 1) {
                return refuse(format!(
                    "the frame at physical address {frame:#x} already belongs to the mapped block or user view at {other:#x}"
                ));
            }
            if frames.contains(&frame) {
                return refuse(format!("they map the frame at physical address {frame:#x} twice"));
            }
            let Some(home) = this.vmap_frame_home(frame).discard_err() else {
                return refuse(format!(
                    "the frame at physical address {frame:#x} holds a live object of a kernel allocator"
                ));
            };
            homes.push(home);
            frames.push(frame);
        }
        // The frames follow each other in one allocation already (a block of
        // the page allocator): the access is checked in it, as without a view.
        if let FrameHome::Allocation(first, off) = &homes[0]
            && homes.iter().enumerate().all(|(i, home)| {
                matches!(home, FrameHome::Allocation(id, o)
                    if id == first && o.bytes() == off.bytes() + i as u64 * page)
            })
        {
            return None;
        }
        match this.new_vmap_object(start, pages * page, frames, &homes, Some(root)).discard_err() {
            Some(id) => Some(id),
            None => refuse("the host cannot map the frames next to each other".to_string()),
        }
    }

    /// Ends the user views of the address space whose page table is current:
    /// the kernel returns to user mode there.
    fn end_user_views(&mut self) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let Some(root) = mirch::physical_mem().page_table().map(|pt| pt.root_paddr() as u64) else {
            return interp_ok(());
        };
        let views: Vec<AllocId> = this
            .machine
            .alloc_addresses
            .borrow()
            .user_views
            .range((root, 0)..=(root, u64::MAX))
            .map(|(_, &(_, id))| id)
            .collect();
        for id in views {
            this.end_vmap_object(id)?;
        }
        interp_ok(())
    }
}

/// An access to `range` of the allocation `alloc_id`, while user views live:
/// through a user view, every page it reaches must still be mapped to the
/// frame the view holds, in the page table of the view's address space,
/// which is current; through another allocation, it must not reach a frame
/// that a user view holds.
pub(crate) fn check_user_view_access<'tcx>(
    machine: &MiriMachine<'tcx>,
    alloc_id: AllocId,
    range: rustc_middle::mir::interpret::AllocRange,
) -> InterpResult<'tcx> {
    let global_state = machine.alloc_addresses.borrow();
    if global_state.user_views.is_empty() || range.size.bytes() == 0 {
        return interp_ok(());
    }
    let page = mirch::page_size() as u64;
    let (start, end) = (range.start.bytes(), range.end().bytes());
    if let Some(vmap) = global_state.vmap_objects.get(&alloc_id) {
        let Some(root) = vmap.root else { return interp_ok(()) };
        let pt = mirch::physical_mem().page_table();
        let current = pt.map(|pt| pt.root_paddr() as u64);
        if current != Some(root) {
            throw_unsup_format!(
                "KMiri: a reference of the kernel to the user memory at {:#x}, made in the address space with the page table at {root:#x}, is used while {} is current",
                vmap.addr + start,
                current.map_or("no page table".to_string(), |r| format!("the page table at {r:#x}"))
            );
        }
        for i in start / page..=(end - 1) / page {
            let vaddr = vmap.addr + i * page;
            let now = pt.and_then(|pt| mirch::cpu_page_walk(pt, vaddr as usize)).map(|p| p as u64);
            if now != Some(vmap.frames[i as usize]) {
                throw_unsup_format!(
                    "KMiri: the page table changed under a reference of the kernel to user memory: {vaddr:#x} maps {} instead of the frame at physical address {:#x}, which the reference still reaches",
                    now.map_or("nothing".to_string(), |p| format!("{p:#x}")),
                    vmap.frames[i as usize]
                );
            }
        }
        return interp_ok(());
    }
    let Some(&base) = global_state.base_paddr.get(&alloc_id) else { return interp_ok(()) };
    let (first, last) = (base + start, base + end);
    let mut frame = first - first % page;
    while frame < last {
        if let Some(&(id, _)) = global_state.vmap_frames.get(&frame)
            && let Some(view) = global_state.vmap_objects.get(&id)
            && view.root.is_some()
        {
            throw_unsup_format!(
                "KMiri: an access reaches the frame at physical address {frame:#x} through a pointer made before the user view at {:#x} took the frame; KMiri does not keep the two in step",
                view.addr
            );
        }
        frame += page;
    }
    interp_ok(())
}
