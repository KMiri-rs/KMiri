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
//!
//! # User views
//!
//! A kernel also uses the user range of an address space as one block: it
//! makes a reference to a buffer of a system call (`&[u8]` over the user
//! address and length it was given), and a buffer longer than what is left of
//! its first page runs over frames that need not follow each other either.
//! The user program owns that memory, so no allocator of the kernel announces
//! it. KMiri makes the block itself, as a vmap object over the frames of the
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
//! back to the page allocator. While it lives, an access through it to a page
//! that the page table no longer maps to the frame the view holds (the kernel
//! remapped the page, or another address space is current), and an access to
//! one of its frames through a pointer made before the view (whose allocation
//! no longer holds what the frame holds), are not supported: KMiri reports
//! them. Where a view cannot be made (a frame belongs to another view, holds
//! an object of a kernel allocator, is mapped twice, or the range is longer
//! than `MAX_USER_VIEW_PAGES`), KMiri says why on stderr and the access goes
//! on as without one.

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
    /// For a user view: the root of the page table of its address space.
    pub root: Option<u64>,
}

/// The most pages a user view spans.
pub const MAX_USER_VIEW_PAGES: u64 = 1024;

impl super::GlobalStateInner {
    /// The live vmap object whose range holds `vaddr`.
    pub fn vmap_at(&self, vaddr: u64) -> Option<AllocId> {
        let (&base, &(size, id)) = self.vmaps.range(..=vaddr).next_back()?;
        (vaddr - base < size).then_some(id)
    }

    /// The live user view of the address space with the page table at `root`
    /// whose range holds `vaddr`: its base, size and allocation.
    pub fn user_view_at(&self, root: u64, vaddr: u64) -> Option<(u64, u64, AllocId)> {
        let (&(r, base), &(size, id)) = self.user_views.range(..=(root, vaddr)).next_back()?;
        (r == root && vaddr - base < size).then_some((base, size, id))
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
            if let Some(view) = this.machine.alloc_addresses.borrow().user_view_of_frame(frame) {
                throw_unsup_format!(
                    "KMiri: the vmap object {addr:#x}..{end:#x} maps the frame at physical address {frame:#x}, which the user view at {view:#x} holds; KMiri does not keep the two in step"
                );
            }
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
        let alloc_id = this.new_vmap_object(addr, size, frames, &homes, None)?;
        let tag = this.object_root_tag(alloc_id);
        interp_ok(Pointer::new(Some(Provenance::Concrete { alloc_id, tag }), Size::from_bytes(addr)))
    }

    /// Makes the allocation of a vmap object of `size` bytes at `addr` over
    /// `frames`, whose bytes were in `homes`, and registers it: a user view of
    /// the address space with the page table at `root`, or else an object of
    /// `kern_miri_vmap_born`.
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
                "KMiri: the host cannot map the {} frames of the vmap object at {addr:#x} next to each other (it needs Linux, a shared physical memory and pages of the guest's size)",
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
            match root {
                Some(root) => global_state.user_views.insert((root, addr), (size, alloc_id)),
                None => global_state.vmaps.insert(addr, (size, alloc_id)),
            };
            for (i, &frame) in frames.iter().enumerate() {
                global_state.vmap_frames.insert(frame, (alloc_id, i as u64 * page));
            }
            global_state
                .vmap_objects
                .insert(alloc_id, Vmap { addr, size, frames, host: host as usize, root });
        }
        expose_tag(addr as usize, alloc_id, this);
        interp_ok(alloc_id)
    }

    /// `kern_miri_vmap_died`: the kernel unmaps the vmap object at `ptr`.
    fn kernel_vmap_died(&mut self, ptr: Pointer) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let addr = ptr.addr().bytes();
        let page = mirch::page_size() as u64;
        let Some(&(_, alloc_id)) = this.machine.alloc_addresses.borrow().vmaps.get(&addr) else {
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
        let frames = this.machine.alloc_addresses.borrow().vmap_objects[&alloc_id].frames.clone();
        for (i, &frame) in frames.iter().enumerate() {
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
        this.end_vmap_object(alloc_id)
    }

    /// Ends the live vmap object `alloc_id`: what it holds goes back to its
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
            match vmap.root {
                Some(root) => global_state.user_views.remove(&(root, addr)),
                None => global_state.vmaps.remove(&addr),
            };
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
        // SAFETY: `new_vmap_object` mapped them with `map_frames`.
        unsafe { mirch::unmap_frames(vmap.host as *mut u8, vmap.frames.len()) };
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
                    "the frame at physical address {frame:#x} already belongs to the vmap object or user view at {other:#x}"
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
