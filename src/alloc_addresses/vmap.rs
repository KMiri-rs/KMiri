//! Objects that are contiguous in the kernel's virtual address space but not
//! in physical memory.
//!
//! A kernel maps frames that are scattered in physical memory at consecutive
//! virtual addresses, and uses the range as one block (Linux's and DragonOS's
//! `vmalloc`, Asterinas's `KVirtArea`). An allocation of the interpreter is
//! contiguous memory, so such a block is no allocation as the frames' own
//! allocations are. The kernel tells KMiri about it:
//!
//! - `kern_miri_vmap_born(ptr, size)`, after the kernel mapped the frames of
//!   `size` bytes at the page-aligned address `ptr`: KMiri walks the page
//!   table for the frames and makes one allocation of `size` bytes, based at
//!   `ptr`, and returns a pointer to it. It keeps what the frames held: the
//!   bytes, their initialization state and the provenance of the pointers in
//!   them, which it takes from the allocations the frames belong to (a pool of
//!   the page allocator, see `kernel_object.rs`).
//! - `kern_miri_vmap_died(ptr)`, before the kernel unmaps the range: the
//!   allocation ends, and what it held goes back to the frames' allocations.
//!
//! While the object lives, an access through its range or through another
//! mapping of one of its frames (the kernel's linear mapping) is to the
//! object, at the offset of that byte in it, as the hardware would reach the
//! same byte. An access through another mapping that runs from one frame into
//! a frame that does not follow it in the object finds no allocation: the
//! bytes it reaches are not the object's next ones. A pointer derived from the object that leaves its range is out
//! of bounds, and one used after `kern_miri_vmap_died` is a use-after-free.
//!
//! The bytes are not copied: the host maps the frames of its simulated
//! physical memory a second time, one after the other, and the allocation
//! owns that mapping. So a device that writes a frame by physical address
//! (DMA) and the kernel that reads it through the object see the same bytes.
//! A host that cannot do this (the physical memory is no shared file, see
//! `PhysicalMemory::map_buffer`) reports `kern_miri_vmap_born` as unsupported.
//!
//! Reported: a range whose pages are not all mapped, a frame that already
//! belongs to a live vmap object, a frame that holds a live object of a
//! kernel allocator, a range that overlaps a live vmap object, a page table
//! that maps the range to other frames by the time of `kern_miri_vmap_died`,
//! and a frame that goes back to the page allocator while a vmap object holds
//! it. Objects of a kernel allocator inside a vmap object are not supported
//! yet.

use rustc_abi::{Align, Size};
use rustc_middle::mir::interpret::alloc_range;
use rustc_middle::ty::Mutability;

use super::expose_tag;
use crate::*;

/// A vmap object of the interpreter (live, or dead and not yet freed).
#[derive(Debug, Clone)]
pub struct Vmap {
    /// The kernel virtual address of its first byte.
    pub addr: u64,
    pub size: u64,
    /// The frame of each of its pages, by page.
    pub frames: Vec<u64>,
    /// The host mapping that holds its bytes (`mirch::map_frames`).
    pub host: usize,
}

impl super::GlobalStateInner {
    /// The live vmap object whose range holds `vaddr`.
    pub fn vmap_at(&self, vaddr: u64) -> Option<AllocId> {
        let (&base, &(size, id)) = self.vmaps.range(..=vaddr).next_back()?;
        (vaddr - base < size).then_some(id)
    }

    /// The live vmap object that holds the frame of `paddr`, and the offset of
    /// that byte in it.
    pub fn vmap_frame_at(&self, paddr: u64) -> Option<(AllocId, u64)> {
        if self.vmap_frames.is_empty() {
            return None;
        }
        let page = mirch::page_size() as u64;
        let &(id, off) = self.vmap_frames.get(&(paddr - paddr % page))?;
        Some((id, off + paddr % page))
    }

    /// The offset in the vmap object `alloc_id` that an access at `vaddr`
    /// (translated to `paddr`, if mapped) is at.
    pub fn vmap_offset(&self, alloc_id: AllocId, vaddr: u64, paddr: Option<u64>) -> Option<u64> {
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

    /// Whether the `len` bytes at `offset` of the vmap object `alloc_id` lie in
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

    /// A frame among the pages of `start..end` that a live vmap object holds.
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

/// Where the bytes of a frame were before it went into a vmap object.
pub enum FrameHome {
    /// In this allocation (a pool), at this offset.
    Allocation(AllocId, Size),
    /// Raw bytes of an untyped page, with the page's initialization shadow.
    Raw,
}

impl<'tcx> EvalContextExt<'tcx> for crate::MiriInterpCx<'tcx> {}
pub trait EvalContextExt<'tcx>: crate::MiriInterpCxExt<'tcx> {
    /// The allocation that a frame's bytes belong to when no vmap object holds it.
    fn vmap_frame_home(&self, frame: u64) -> InterpResult<'tcx, FrameHome> {
        let this = self.eval_context_ref();
        let page = mirch::page_size() as u64;
        {
            let global_state = this.machine.alloc_addresses.borrow();
            if let Some((&base, &(size, _))) = global_state.objects.range(..frame + page).next_back()
                && base + size > frame
            {
                throw_ub_format!(
                    "the frame at physical address {frame:#x}, mapped for a vmap object, holds a live object of a kernel allocator (at physical address {base:#x}..{:#x})",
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

    /// `kern_miri_vmap_born`: the kernel mapped `size` bytes at `ptr`.
    fn kernel_vmap_born(&mut self, ptr: Pointer, size: u64) -> InterpResult<'tcx, Pointer> {
        let this = self.eval_context_mut();
        let addr = ptr.addr().bytes();
        let page = mirch::page_size() as u64;
        if size == 0 || addr % page != 0 {
            throw_unsup_format!(
                "KMiri: a vmap object starts at a page boundary and has at least one byte ({size} bytes at {addr:#x})"
            );
        }
        let end = addr.checked_add(size).unwrap_or(u64::MAX);
        {
            let global_state = this.machine.alloc_addresses.borrow();
            if let Some((&base, &(len, _))) = global_state.vmaps.range(..end).next_back()
                && base + len > addr
            {
                throw_ub_format!(
                    "the vmap object {addr:#x}..{end:#x} overlaps the live vmap object at {base:#x}..{:#x}",
                    base + len
                );
            }
        }
        let pages = size.div_ceil(page);
        let mut frames = Vec::with_capacity(pages as usize);
        let mut homes = Vec::with_capacity(pages as usize);
        for i in 0..pages {
            let vaddr = addr + i * page;
            let Some(frame) = mirch::physical_mem()
                .page_table()
                .and_then(|pt| mirch::cpu_page_walk(pt, vaddr as usize))
            else {
                throw_ub_format!(
                    "the vmap object {addr:#x}..{end:#x} is not mapped at {vaddr:#x}"
                );
            };
            let frame = frame as u64;
            if let Some((_, other)) = this.machine.alloc_addresses.borrow().vmap_frame_in(frame, frame + 1) {
                throw_ub_format!(
                    "the frame at physical address {frame:#x}, mapped at {vaddr:#x}, already belongs to the live vmap object at {other:#x}"
                );
            }
            if frames.contains(&frame) {
                throw_unsup_format!(
                    "KMiri: the vmap object {addr:#x}..{end:#x} maps the frame at physical address {frame:#x} twice"
                );
            }
            homes.push(this.vmap_frame_home(frame)?);
            frames.push(frame);
        }
        let Some(host) = mirch::map_frames(&frames) else {
            throw_unsup_format!(
                "KMiri: the host cannot map the {pages} frames of the vmap object at {addr:#x} next to each other (it needs Linux, a shared physical memory and pages of the guest's size)"
            );
        };
        // SAFETY: `map_frames` mapped `pages` pages at `host`; they stay mapped
        // until the allocation is gone (`kernel_vmap_died`).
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
        let alloc_id = this.tcx.reserve_alloc_id();
        let kind = MemoryKind::Machine(MiriMemoryKind::Kernel);
        let extra =
            MiriMachine::init_allocation(this, alloc_id, kind, allocation.size(), allocation.align)
                .unwrap();
        this.memory.alloc_map().insert(alloc_id, (kind, allocation.with_extra(extra)));
        {
            let mut global_state = this.machine.alloc_addresses.borrow_mut();
            // Not in `int_to_ptr_map`: the object is found by its virtual range
            // and by its frames.
            global_state.base_paddr.insert(alloc_id, frames[0]);
            global_state.exposed.insert(alloc_id);
            global_state.vmaps.insert(addr, (size, alloc_id));
            for (i, &frame) in frames.iter().enumerate() {
                global_state.vmap_frames.insert(frame, (alloc_id, i as u64 * page));
            }
            global_state
                .vmap_objects
                .insert(alloc_id, Vmap { addr, size, frames, host: host as usize });
        }
        expose_tag(addr as usize, alloc_id, this);
        let tag = this.object_root_tag(alloc_id);
        interp_ok(Pointer::new(Some(Provenance::Concrete { alloc_id, tag }), Size::from_bytes(addr)))
    }

    /// `kern_miri_vmap_died`: the kernel unmaps the vmap object at `ptr`.
    fn kernel_vmap_died(&mut self, ptr: Pointer) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let addr = ptr.addr().bytes();
        let page = mirch::page_size() as u64;
        let Some(&(size, alloc_id)) = this.machine.alloc_addresses.borrow().vmaps.get(&addr) else {
            if let Some(id) = this.machine.alloc_addresses.borrow().vmap_at(addr) {
                let base = this.machine.alloc_addresses.borrow().vmap_objects[&id].addr;
                throw_ub_format!(
                    "unmapping the vmap object at {addr:#x}, which is inside the vmap object at {base:#x} but not at its start"
                );
            }
            throw_ub_format!(
                "unmapping the vmap object at {addr:#x}, which is not a live vmap object: it was already unmapped, or never announced"
            );
        };
        let vmap = this.machine.alloc_addresses.borrow().vmap_objects[&alloc_id].clone();
        for (i, &frame) in vmap.frames.iter().enumerate() {
            let vaddr = addr + i as u64 * page;
            let now = mirch::physical_mem()
                .page_table()
                .and_then(|pt| mirch::cpu_page_walk(pt, vaddr as usize))
                .map(|paddr| paddr as u64);
            if now != Some(frame) {
                throw_ub_format!(
                    "the page table changed under the vmap object at {addr:#x}: {vaddr:#x} maps {} instead of the frame at physical address {frame:#x}",
                    now.map_or("nothing".to_string(), |p| format!("{p:#x}"))
                );
            }
        }
        // What the object held goes back to the frames.
        for (i, &frame) in vmap.frames.iter().enumerate() {
            let at = Size::from_bytes(i as u64 * page);
            let len = Size::from_bytes(page.min(size - i as u64 * page));
            let (init, provenance) = {
                let object = this.get_alloc_raw(alloc_id)?;
                let range = alloc_range(at, len);
                (object.init_mask().prepare_copy(range), object.provenance_prepare_copy(range, this))
            };
            match this.vmap_frame_home(frame)? {
                FrameHome::Allocation(id, off) => {
                    let (dst, _) = this.get_alloc_raw_mut(id)?;
                    dst.init_mask_apply_copy(init, alloc_range(off, len), 1);
                    dst.provenance_apply_copy(provenance, alloc_range(off, len), 1);
                }
                FrameHome::Raw =>
                    if let Some(mask) =
                        mirch::physical_mem_mut().init_masks.get_mut(&(frame as usize))
                    {
                        mask.init_mask_apply_copy(init, alloc_range(Size::ZERO, len), 1);
                    },
            }
        }
        {
            let mut global_state = this.machine.alloc_addresses.borrow_mut();
            global_state.vmaps.remove(&addr);
            for frame in &vmap.frames {
                global_state.vmap_frames.remove(frame);
            }
        }
        let tag = this.object_root_tag(alloc_id);
        this.deallocate_ptr(
            Pointer::new(Some(Provenance::Concrete { alloc_id, tag }), Size::from_bytes(addr)),
            Some((Size::from_bytes(size), Align::from_bytes(page).unwrap())),
            MemoryKind::Machine(MiriMemoryKind::Kernel),
        )?;
        // The allocation is gone, and with it every use of its bytes.
        // SAFETY: `kernel_vmap_born` mapped them with `map_frames`.
        unsafe { mirch::unmap_frames(vmap.host as *mut u8, vmap.frames.len()) };
        interp_ok(())
    }
}
