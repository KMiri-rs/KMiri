use std::alloc::Layout;
use std::collections::{BTreeMap, BTreeSet};

use rustc_abi::{Align, Size};
use rustc_middle::mir::interpret::{CheckInAllocMsg, alloc_range};
use rustc_middle::ty::{self, Mutability, Ty};

use super::{PageFaultCause, PageTable, StaleTlbUse, TlbState};
use super::config::*;
use crate::alloc::MiriAllocParams;
use crate::concurrency::VClock;
use crate::mirch::config;
use crate::*;

static mut PHYSICAL_MEM: PhysicalMemory = PhysicalMemory::empty();

/// Inits a page-based pseudo physical memory for the KernMiri.
///
/// The memory size and page size are defined in [`self::config`].
pub fn init_pseudo_physical_mem(
    config: PhysConfig,
    page_table_enabled: bool,
    memory_map: Vec<super::MemoryMapEntry>,
) {
    *physical_mem_mut() = PhysicalMemory::new(config, page_table_enabled, memory_map);
}

/// Puts the contents of the `[[kalloc]]` regions that name a `file` into
/// physical memory, before the program starts.
pub fn preload_kalloc_files(toml: &super::KMiriConfigToml) {
    for kalloc in toml.kallocs() {
        if kalloc.contents.is_empty() {
            continue;
        }
        // SAFETY: the configuration checked that the contents fit in the
        // region, and the region lies in the simulated physical memory.
        unsafe {
            std::ptr::copy_nonoverlapping(
                kalloc.contents.as_ptr(),
                paddr_to_mem(kalloc.base_addr),
                kalloc.contents.len(),
            );
        }
    }
}

/// Returns the machine's firmware memory map entries.
pub fn memory_map() -> &'static [super::MemoryMapEntry] {
    &physical_mem().memory_map
}

/// Returns whether physical address `paddr` lies in a usable RAM region.
pub fn is_ram_paddr(paddr: usize) -> bool {
    let p = paddr as u64;
    physical_mem()
        .memory_map
        .iter()
        .any(|e| e.kind == super::MemoryMapKind::Usable && p >= e.base && p < e.base + e.len)
}

/// Returns whether the entire byte range `[paddr, paddr + len)` lies in usable RAM.
pub fn is_ram_range(paddr: usize, len: usize) -> bool {
    if len == 0 {
        return is_ram_paddr(paddr);
    }
    let Some(end) = (paddr as u64).checked_add(len as u64) else {
        return false;
    };
    let mut cur = paddr as u64;
    for e in &physical_mem().memory_map {
        if e.kind != super::MemoryMapKind::Usable {
            continue;
        }
        let e_end = e.base + e.len;
        if e.base <= cur && e_end > cur {
            cur = e_end;
            if cur >= end {
                return true;
            }
        }
    }
    false
}

/// Whether no page in `[paddr, end)` has been taken: each is `Unused`, `NonRam`
/// or beyond the physical memory.
pub fn pages_unused(paddr: u64, end: u64) -> bool {
    let page = page_size() as u64;
    (paddr / page..end.div_ceil(page)).all(|index| {
        matches!(
            physical_mem().page_states.get(index as usize),
            None | Some(PageState::Unused | PageState::NonRam)
        )
    })
}

/// Returns whether the page at `paddr` is a non-RAM hole/reserved page inside `[0, total_mem_size)`.
pub fn is_non_ram_page(paddr: usize) -> bool {
    let index = paddr / page_size();
    physical_mem().page_states.get(index) == Some(&PageState::NonRam)
}

/// Returns an immutable reference to `PhysicalMemory` instance.
pub fn physical_mem<'a>() -> &'a PhysicalMemory {
    #[allow(clippy::deref_addrof)]
    unsafe {
        &*(&raw const PHYSICAL_MEM)
    }
}

/// Returns a mutable reference to `PhysicalMemory` instance.
pub fn physical_mem_mut<'a>() -> &'a mut PhysicalMemory {
    #[allow(clippy::deref_addrof)]
    unsafe {
        &mut *(&raw mut PHYSICAL_MEM)
    }
}

/// Convert a physical address to a pointer that point to
/// the corresponding position of the simulated physical memory.
pub fn paddr_to_mem(paddr: usize) -> *mut u8 {
    unsafe { physical_mem().mem.add(paddr) }
}

/// Checks whether a pointer points to the simulated physical memory, or to a
/// second mapping of some of its frames (`map_frames`).
pub fn is_in_physical_mem(ptr: *const ()) -> bool {
    let physical_mem = physical_mem();
    #[allow(clippy::as_conversions)]
    let addr = ptr as usize;
    (physical_mem.mem as usize..physical_mem.mem as usize + total_mem_size()).contains(&addr)
        || FRAME_MAPPINGS.lock().unwrap().iter().any(|&(base, len)| (base..base + len).contains(&addr))
}

/// The host ranges of `map_frames`: start and length.
static FRAME_MAPPINGS: std::sync::Mutex<Vec<(usize, usize)>> = std::sync::Mutex::new(Vec::new());

/// Maps the frames at the physical addresses `frames` once more on the host,
/// one after the other, and returns where: the bytes there are the bytes of
/// the frames, as through two virtual mappings of the same frames. `None` if
/// the host cannot: the physical memory is no shared file, or a host page is
/// not a page of the machine.
pub fn map_frames(frames: &[u64]) -> Option<*mut u8> {
    let fd = physical_mem().mem_fd;
    let page = page_size();
    if fd < 0 || frames.is_empty() {
        return None;
    }
    #[cfg(unix)]
    // SAFETY: a fresh reservation, whose pages are replaced one by one by
    // mappings of the physical memory file; every failure is checked.
    unsafe {
        if libc::sysconf(libc::_SC_PAGESIZE) != page as libc::c_long {
            return None;
        }
        let len = frames.len() * page;
        let base = libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_NONE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE,
            -1,
            0,
        );
        if base == libc::MAP_FAILED {
            return None;
        }
        for (i, &frame) in frames.iter().enumerate() {
            let at = libc::mmap(
                base.cast::<u8>().add(i * page).cast(),
                page,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED | libc::MAP_FIXED,
                fd,
                frame as libc::off_t,
            );
            if at == libc::MAP_FAILED {
                libc::munmap(base, len);
                return None;
            }
        }
        FRAME_MAPPINGS.lock().unwrap().push((base as usize, len));
        return Some(base.cast());
    }
    #[allow(unreachable_code)]
    None
}

/// Undoes `map_frames` for the `pages` frames mapped at `base`.
///
/// # Safety
/// Nothing uses the bytes at `base` any more.
pub unsafe fn unmap_frames(base: *mut u8, pages: usize) {
    let len = pages * page_size();
    FRAME_MAPPINGS.lock().unwrap().retain(|&(b, _)| b != base as usize);
    #[cfg(unix)]
    unsafe {
        libc::munmap(base.cast(), len);
    }
}

pub fn is_in_cpu_local_section(paddr: usize) -> bool {
    (cpu_local_start_addr()..cpu_local_end_addr()).contains(&paddr)
}

/// Creates an `Allocation` at `paddr` with `layout`.
///
/// The `paddr` is the physical address in the OS. This method will
/// put the backend bytes of created allocation in the corresponding
/// position of the simulated physical memory.
pub fn create_allocation_at(
    paddr: usize,
    layout: Layout,
    params: MiriAllocParams,
) -> Allocation<Provenance, (), MiriAllocBytes> {
    unsafe {
        let start = paddr_to_mem(paddr);
        let buffer = std::slice::from_raw_parts(start, layout.size());
        let mut allocation = Allocation::<Provenance, (), MiriAllocBytes>::from_bytes(
            std::borrow::Cow::Borrowed(buffer),
            Align::from_bytes(layout.align() as u64).unwrap(),
            Mutability::Mut,
            params,
        );

        // Take the initialization state from the per-page shadows. An
        // allocation can span several pages (a large heap object), so walk
        // it one page at a time.
        let init_masks = &physical_mem().init_masks;
        let mut done = 0;
        while done < layout.size() {
            let offset = (paddr + done) % page_size();
            let chunk = (page_size() - offset).min(layout.size() - done);
            if let Some(mask_allocation) = init_masks.get(&(paddr + done - offset)) {
                let init_copy =
                    mask_allocation.init_mask().prepare_copy((offset..offset + chunk).into());
                allocation.init_mask_apply_copy(init_copy, (done..done + chunk).into(), 1);
            }
            done += chunk;
        }
        allocation
    }
}

#[derive(Debug)]
pub struct KernelMem {
    pub alloc_id: AllocId,
    #[allow(unused)]
    pub provenance: Vec<String>,
    pub size: u64,
    pub align: u64,
    pub buffer_ptr: *const u8,
}

pub fn free_kernel_allocations(ecx: &mut MiriInterpCx<'_>, v_kernel_mem: Vec<KernelMem>) {
    // v_kernel_mem.sort_unstable_by_key(|m| m.buffer_ptr);
    // log!("v_kernel_mem={v_kernel_mem:#?}");

    let physical_buffer_start = physical_mem().mem as usize;
    let physical_buffer_len = config::total_mem_size();
    let physical_buffer_end = physical_buffer_start + physical_buffer_len;

    for kernel_mem in &v_kernel_mem {
        let KernelMem { alloc_id, size, align, buffer_ptr, .. } = kernel_mem;
        let buffer_ptr = *buffer_ptr as usize;
        // The register window of a device is not physical memory
        // (`device_window_allocation`), and a vmap object lies in a second
        // mapping of its frames (`vmap.rs`).
        let device = ecx.machine.alloc_addresses.borrow().device_allocs.contains(alloc_id)
            || ecx.machine.alloc_addresses.borrow().vmap_objects.contains_key(alloc_id);
        if !device
            && !(physical_buffer_start <= buffer_ptr
                && buffer_ptr + kernel_mem.size as usize <= physical_buffer_end)
        {
            panic!(
                "{kernel_mem:?} doesn't belong to physical_mem {physical_buffer_start:#x}..{physical_buffer_end:#x}"
            );
        }

        // FIXME: why does kernel_mem has provenance?
        // assert!(provenance.is_empty(), "{kernel_mem:?} should not have provenance!");

        ecx.machine.free_alloc_id(
            *alloc_id,
            Size::from_bytes(*size),
            Align::from_bytes(*align).unwrap(),
            MemoryKind::Machine(MiriMemoryKind::Kernel),
        );
        ecx.memory.alloc_map().remove(alloc_id);
    }

    // SAFETY: free the whole physical buffer.
    unsafe { PhysicalMemory::unmap_buffer(physical_buffer_start as *mut u8, physical_mem().mem_fd) };
}

/// Returns `(start, len, align)` of the typed object that contains `paddr`, on a
/// page typed as `page_type` with `slot_size`. A typed object is backed by one
/// Miri allocation (created lazily by `lazy_alloc_typed_slot_allocation`).
///
/// - `Slab`: the page holds independent slots laid out from the page start with
///   `step_by(slot_size)`. The slot size need not be a power of two or divide
///   the page size, so the last slot is clipped at the page end: the slab owns
///   only its page. Slot starts are aligned to the largest power of two that
///   divides the slot size.
/// - `PageTable`: the whole page is one object, an array of page-table entries
///   of `slot_size` bytes each. Code indexes entries with pointer arithmetic
///   from the page start (`(page as *mut Entry).add(i)`), which is in bounds
///   only if the object spans the page.
/// - Other kinds: one object per `slot_size` bytes.
pub fn typed_object_span(
    paddr: usize,
    page_type: TypedKind,
    slot_size: usize,
) -> (usize, usize, usize) {
    let page_size = page_size();
    let page_start = paddr - paddr % page_size;
    match page_type {
        TypedKind::Slab => {
            let slot_start = page_start + (paddr - page_start) / slot_size * slot_size;
            let slot_len = slot_size.min(page_start + page_size - slot_start);
            (slot_start, slot_len, 1 << slot_size.trailing_zeros())
        }
        TypedKind::PageTable => (page_start, page_size, page_size),
        _ => (paddr - paddr % slot_size, slot_size, slot_size),
    }
}

/// Frees `count` pages at `paddr` in the simulated physical memory.
pub fn dealloc_pages<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    paddr: usize,
    count: usize,
) -> InterpResult<'tcx, ()> {
    // A kernel object still on the freed pages ends with them, as if freed: a
    // later access through it is a use-after-free, a later free of it a
    // double free. Freeing the pages is not itself reported. An object may
    // start on an earlier page.
    let (start, end) = (paddr as u64, (paddr + page_size() * count) as u64);
    let ended: Vec<(u64, AllocId, u64)> = {
        let global_state = this.machine.alloc_addresses.borrow();
        global_state
            .objects
            .range(..end)
            .rev()
            // Objects do not overlap: none before the first one that ends
            // before `start` reaches the pages.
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
        this.free_object(Pointer::new(None, Size::from_bytes(addr)), alloc_id, len)?;
    }

    // So does what is on the freed pages of a pool of `kern_miri_pool_born`.
    this.end_dyn_pool_range(start, end)?;

    // And a thread whose stack is on the freed pages.
    this.end_threads_on_frames(start, end)?;

    let mut global_state = this.machine.alloc_addresses.borrow_mut();
    let physical_mem = physical_mem_mut();
    if let Some(tlb) = &physical_mem.tlb {
        tlb.borrow_mut().frames_freed(paddr, count);
    }

    for page_index in 0..count {
        let page_paddr = paddr + page_size() * page_index;
        let page_idx = page_paddr / page_size();
        let page_info = physical_mem.page_states[page_idx];

        if page_info == PageState::NonRam {
            continue;
        }

        if let PageState::Typed { page_type, slot_size } = page_info {
            // Free the allocation of every typed object on the page (see
            // `typed_object_span`).
            let mut actual_paddr = page_paddr;
            while actual_paddr < page_paddr + page_size() {
                let (object_start, object_len, _) =
                    typed_object_span(actual_paddr, page_type, slot_size);
                debug_assert_eq!(object_start, actual_paddr);
                actual_paddr += object_len;
                let pos = global_state
                    .int_to_ptr_map
                    .binary_search_by_key(&(object_start as u64), |(addr, _)| *addr);
                if let Ok(pos) = pos {
                    let dead_id = global_state.int_to_ptr_map[pos].1;
                    physical_mem.free_slab_slots.remove(&dead_id);
                    global_state.int_to_ptr_map.remove(pos);
                    global_state.exposed.remove(&dead_id);
                    global_state.base_paddr.remove(&dead_id);
                    this.memory.alloc_map().remove(&dead_id);
                }
            }
        }
        if physical_mem.page_states[page_idx] == PageState::Unused {
            throw_ub_format!(
                "Page state UB: Attempting to release an unused page. The paddr is 0x{:x}",
                page_paddr
            );
        }
        physical_mem.set_page_state(page_paddr, PageState::Unused);
        physical_mem.remove_init_mask(page_paddr);
    }
    interp_ok(())
}

/// Types `count` pages starting from `paddr` in the simulated physical memory.
pub fn type_pages_at<'tcx>(
    paddr: usize,
    count: usize,
    slot_size: usize,
    page_type: TypedKind,
) -> InterpResult<'tcx, ()> {
    let physical_mem = physical_mem_mut();
    let page_size = page_size();
    let page_state = PageState::Typed { page_type, slot_size };
    for page_index in 0..count {
        let page_paddr = paddr + page_size * page_index;
        physical_mem.set_page_state(page_paddr, page_state);
    }
    // println!(
    //     "[kern_miri_retype_pages] paddr=0x{paddr:x}..0x{:x} => {page_state:?}",
    //     paddr + count * page_size
    // );

    interp_ok(())
}

/// Copies an untyped range `(dst, src, len)` given in virtual addresses.
/// The range is split into page-bounded physical chunks by walking the page
/// table. Every source is snapshotted before writing: virtual mappings can
/// physically overlap. Typed objects must use interpreter memory operations,
/// not this byte-only effect.
pub fn physical_copy<'tcx>(
    mut dst: usize,
    mut src: usize,
    mut len: usize,
) -> InterpResult<'tcx, ()> {
    // The caller hands us virtual addresses, so reject ranges that don't fit in
    // `usize` or the backing memory before the split loop below, where an
    // overflowing `src += chunk_len` could otherwise wrap around forever.
    if dst.checked_add(len).is_none() || src.checked_add(len).is_none() || len > total_mem_size() {
        throw_unsup_format!("untyped physical copy virtual range overflow or too large");
    }

    let page_size = page_size();
    let mem = physical_mem();

    // Walk the virtual range page by page, splitting it into page-bounded
    // chunks (the init-mask shadow is tracked per page, so no chunk may cross
    // a page boundary on either side) and snapshotting each source chunk.
    // Sources are snapshotted before any write because distinct virtual ranges
    // can map onto the same physical page: writing one chunk first would
    // clobber the bytes another chunk has yet to read (memmove-like overlap).
    let mut snapshots = Vec::new();
    while len > 0 {
        // Bytes left until the end of the current page on each side; the
        // smaller one is the longest copy that keeps both sides within a page.
        // Translate each virtual address to physical via the page table,
        // falling back to the identity map when no page table is installed.
        let Some(real_dst) = page_walk_or(dst, || dst) else {
            throw_unsup_format!("untyped physical copy unmapped destination");
        };
        let Some(real_src) = page_walk_or(src, || src) else {
            throw_unsup_format!("untyped physical copy unmapped source");
        };
        // Bytes to copy this iteration: capped by the remaining total and by
        // the page boundary on both sides.
        let chunk_len = {
            let dst_remain = page_size - dst % page_size;
            let src_remain = page_size - src % page_size;
            let remain = core::cmp::min(dst_remain, src_remain);
            core::cmp::min(len, remain)
        };

        for addr in [real_src, real_dst] {
            // Only untyped pages may be copied byte-for-byte; typed pages must
            // go through interpreter memory operations to preserve their tags.
            if mem.page_states.get(addr / page_size) != Some(&PageState::Untyped) {
                throw_unsup_format!("untyped physical copy requires exclusively untyped pages");
            }
            // Every page carries an init-mask allocation that shadows its
            // per-byte initialization state; without it there is nothing to copy.
            let Some(mask) = mem.init_masks.get(&(addr - addr % page_size)) else {
                throw_unsup_format!("untyped physical copy missing initialization shadow");
            };
            // Raw bytes cannot represent pointer provenance, so refuse to copy
            // a page that carries any.
            if mask.provenance().provenances().next().is_some() {
                throw_unsup_format!("untyped physical copy cannot represent pointer provenance");
            }
        }

        // Capture both the raw bytes and their init bitmask: a byte-level copy
        // must move the values *and* which of them are initialized.
        let src_offset = real_src % page_size;
        let source = &mem.init_masks[&(real_src - src_offset)];
        let range = (src_offset..src_offset + chunk_len).into();
        // `.to_vec()` makes this an owned snapshot: `get_bytes_unchecked` returns
        // a slice straight into the physical buffer, and a later write of an
        // earlier chunk must not clobber bytes a later chunk has yet to read.
        let bytes = source.get_bytes_unchecked(range).to_vec();
        let mask = source.init_mask().prepare_copy(range);
        snapshots.push((real_dst, bytes, mask));

        len -= chunk_len;
        src += chunk_len;
        dst += chunk_len;
    }

    // Apply the snapshots. Bounds/state/provenance were checked for every chunk
    // above. Unknown bytes remain unknown; this is a plain byte copy that does
    // not create a new typed allocation or tag.
    let mem = physical_mem_mut();
    for (dst, bytes, mask) in snapshots {
        let dst_offset = dst % page_size;
        let target = mem.init_masks.get_mut(&(dst - dst_offset)).unwrap();
        unsafe {
            core::ptr::copy_nonoverlapping(
                bytes.as_ptr(),
                target.get_bytes_unchecked_raw_mut().add(dst_offset),
                bytes.len(),
            );
        }
        target.init_mask_apply_copy(mask, (dst_offset..dst_offset + bytes.len()).into(), 1);
    }
    interp_ok(())
}

/// Returns the physical address of the `len` bytes at `vaddr`, after checking
/// that they lie on an untyped page and overlap no interpreter allocation.
/// `len` does not cross a page boundary.
pub fn untyped_paddr<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    vaddr: usize,
    len: usize,
    write: bool,
) -> InterpResult<'tcx, usize> {
    let page_size = page_size();
    // The same translation as for any access through a pointer cast from an integer.
    let Some(paddr) = this.kernel_vaddr_to_paddr(vaddr as u64).map(|paddr| paddr as usize) else {
        // Natively the fallible copy would return the number of bytes it could
        // not copy, and the infallible one would fault. Neither is modeled yet.
        throw_unsup_format!("kernel copy touches the unmapped address {vaddr:#x}");
    };
    if paddr % page_size != vaddr % page_size {
        throw_unsup_format!("kernel copy through a mapping that is not page-aligned at {vaddr:#x}");
    }
    if physical_mem().page_states.get(paddr / page_size) != Some(&PageState::Untyped) {
        // Mapped memory that does not hold raw bytes, e.g. a slab page. An
        // invalid access there is reported like any access through a pointer
        // cast from an integer; a valid one is not supported, as the copy
        // reached it from untyped memory.
        let ptr = Pointer::new(Some(Provenance::Wildcard), Size::from_bytes(vaddr as u64));
        let size = Size::from_bytes(len as u64);
        if write {
            this.get_ptr_alloc_mut(ptr, size)?;
        } else {
            this.get_ptr_alloc(ptr, size)?;
        }
        throw_unsup_format!("kernel copy touches {vaddr:#x}, which is not an untyped page");
    }
    // An interpreter allocation placed on untyped pages (a large heap object,
    // a task stack) owns its bytes' initialization state, so the page shadow
    // must not be used for them.
    if let Some(base) = overlapping_allocation(this, paddr, len) {
        throw_unsup_format!(
            "kernel copy range at {vaddr:#x} runs from untyped pages into the interpreter allocation at paddr {base:#x}"
        );
    }
    let Some(mask) = physical_mem().init_masks.get(&(paddr - paddr % page_size)) else {
        throw_unsup_format!("kernel copy missing initialization shadow");
    };
    // Raw bytes cannot represent pointer provenance (as in `physical_copy`).
    if mask.provenance().provenances().next().is_some() {
        throw_unsup_format!("kernel copy cannot represent pointer provenance on untyped pages");
    }
    interp_ok(paddr)
}

/// Returns the physical base address of a live, non-empty interpreter
/// allocation that overlaps the `len` bytes at physical address `paddr`.
fn overlapping_allocation(this: &MiriInterpCx<'_>, paddr: usize, len: usize) -> Option<u64> {
    let (start, end) = (paddr as u64, (paddr + len) as u64);
    let candidates: Vec<(u64, AllocId)> = {
        let global_state = this.machine.alloc_addresses.borrow();
        let map = &global_state.int_to_ptr_map;
        let first = map.partition_point(|(base, _)| *base < start);
        let last = map.partition_point(|(base, _)| *base < end);
        // Allocations do not overlap each other, so besides those starting in
        // the range only the one just below it can reach into it.
        map.range_to_vec(first.saturating_sub(1)..last)
    };
    candidates
        .into_iter()
        .find(|&(base, alloc_id)| {
            let size = this.get_alloc_info(alloc_id).size.bytes();
            size > 0 && base < end && base + size > start
        })
        .map(|(base, _)| base)
}

/// Copies `len` bytes from `src` to `dst`, as the kernel's `memcpy` (natively
/// `volatile_copy_memory`) does.
///
/// Each side of the copy is either one interpreter allocation (this includes a
/// large heap object or a task stack placed on untyped frames) or untyped
/// pages (raw bytes with a per-byte initialization shadow, e.g. a page cache
/// frame):
///
/// - A pointer with the provenance of an allocation names that allocation, and
///   the whole range is checked like any access through the pointer: a freed
///   object or a range past its end is reported.
/// - A pointer without such provenance (a plain integer address, or a pointer
///   cast from one) names the allocation that an access through a pointer cast
///   from that address would find, checked the same way. If there is none, the
///   side is untyped pages. This is exactly as permissive as such an access:
///   e.g. a freed slab slot is covered by a stand-in allocation, and an address
///   one past the end of an allocation is not attributed to it.
///
/// A side reached through user mappings (no provenance, and the first page
/// is one that user mode may read) that runs over a page boundary is taken
/// page by page, as the MMU does: consecutive user pages are frames that need
/// not belong to one allocation. Each page-bounded chunk of it is the
/// allocation that holds the chunk, checked for the chunk, or untyped pages.
///
/// If both sides are single allocations, this is the interpreter's own overlapping
/// copy, which also carries pointer provenance. Otherwise the copy goes in
/// page-bounded chunks, and every chunk of the source is read before any is
/// written, so overlapping ranges behave like `memmove`. Allocations are read
/// and written with the usual checks (aliasing model, data races).
/// Initialization state is copied byte by byte in both directions; pointer
/// provenance is not, as raw bytes cannot hold it. An untyped side that runs
/// into an allocation is not supported.
pub fn kernel_copy<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    dst: Pointer,
    src: Pointer,
    len: usize,
) -> InterpResult<'tcx, ()> {
    if len == 0 {
        return interp_ok(());
    }
    let (dst_addr, src_addr) = (dst.addr().bytes() as usize, src.addr().bytes() as usize);
    if dst_addr.checked_add(len).is_none() || src_addr.checked_add(len).is_none() {
        throw_unsup_format!("kernel copy virtual range overflow");
    }
    let size = Size::from_bytes(len as u64);

    // Returns the pointer to access the side through if it is an allocation.
    let allocation =
        |this: &MiriInterpCx<'tcx>, ptr: Pointer| -> InterpResult<'tcx, Option<Pointer>> {
            let ptr = if let Some(Provenance::Concrete { .. }) = ptr.provenance {
                ptr
            } else {
                let ptr = Pointer::new(Some(Provenance::Wildcard), ptr.addr());
                if this.ptr_try_get_alloc_id(ptr, len as i64).is_err() {
                    return interp_ok(None);
                }
                ptr
            };
            this.check_ptr_access(ptr, size, CheckInAllocMsg::MemoryAccess)?;
            interp_ok(Some(ptr))
        };
    let page_size = page_size();
    let per_page = |ptr: Pointer| {
        let addr = ptr.addr().bytes() as usize;
        !matches!(ptr.provenance, Some(Provenance::Concrete { .. }))
            && addr % page_size + len > page_size
            && physical_mem().page_table().is_some_and(|pt| pt.user_walk(addr, false).is_ok())
    };
    let (src_pages, dst_pages) = (per_page(src), per_page(dst));
    let src_allocation = if src_pages { None } else { allocation(this, src)? };
    let dst_allocation = if dst_pages { None } else { allocation(this, dst)? };
    if let (Some(src), Some(dst)) = (src_allocation, dst_allocation) {
        return this.mem_copy(src, dst, size, false);
    }
    // The allocation that holds the chunk of `n` bytes at `done` of a side.
    let chunk_allocation = |this: &MiriInterpCx<'tcx>,
                            whole: Option<Pointer>,
                            pages: bool,
                            addr: usize,
                            done: usize,
                            n: usize|
     -> InterpResult<'tcx, Option<Pointer>> {
        if !pages {
            return interp_ok(whole.map(|ptr| ptr.wrapping_offset(Size::from_bytes(done as u64), this)));
        }
        let ptr = Pointer::new(Some(Provenance::Wildcard), Size::from_bytes((addr + done) as u64));
        if this.ptr_try_get_alloc_id(ptr, n as i64).is_err() {
            return interp_ok(None);
        }
        this.check_ptr_access(ptr, Size::from_bytes(n as u64), CheckInAllocMsg::MemoryAccess)?;
        interp_ok(Some(ptr))
    };
    if len > total_mem_size() {
        throw_unsup_format!("kernel copy larger than physical memory");
    }

    let mut snapshots = Vec::new();
    let mut done = 0;
    while done < len {
        let (s, d) = (src_addr + done, dst_addr + done);
        let n = (page_size - s % page_size).min(page_size - d % page_size).min(len - done);
        let chunk = Size::from_bytes(n as u64);
        let snapshot = if let Some(ptr) =
            chunk_allocation(this, src_allocation, src_pages, src_addr, done, n)?
        {
            this.get_ptr_alloc(ptr, chunk)?;
            let (alloc_id, offset, _) = this.ptr_get_alloc_id(ptr, n as i64)?;
            let alloc = this.get_alloc_raw(alloc_id)?;
            let range = alloc_range(offset, chunk);
            (alloc.get_bytes_unchecked(range).to_vec(), alloc.init_mask().prepare_copy(range))
        } else {
            let paddr = untyped_paddr(this, s, n, false)?;
            let offset = paddr % page_size;
            let mask = &physical_mem().init_masks[&(paddr - offset)];
            let range = (offset..offset + n).into();
            (mask.get_bytes_unchecked(range).to_vec(), mask.init_mask().prepare_copy(range))
        };
        snapshots.push((done, snapshot));
        done += n;
    }

    for (done, (bytes, init)) in snapshots {
        let n = bytes.len();
        if let Some(ptr) = chunk_allocation(this, dst_allocation, dst_pages, dst_addr, done, n)? {
            this.write_bytes_ptr(ptr, bytes)?;
            let (alloc_id, offset, _) = this.ptr_get_alloc_id(ptr, n as i64)?;
            let (alloc, _) = this.get_alloc_raw_mut(alloc_id)?;
            alloc.init_mask_apply_copy(init, alloc_range(offset, Size::from_bytes(n as u64)), 1);
        } else {
            let paddr = untyped_paddr(this, dst_addr + done, n, true)?;
            let offset = paddr % page_size;
            let mask = physical_mem_mut().init_masks.get_mut(&(paddr - offset)).unwrap();
            unsafe {
                core::ptr::copy_nonoverlapping(
                    bytes.as_ptr(),
                    mask.get_bytes_unchecked_raw_mut().add(offset),
                    n,
                );
            }
            mask.init_mask_apply_copy(init, (offset..offset + n).into(), 1);
        }
    }
    interp_ok(())
}

/// A page fault: what an access that may fault, as a CPU instruction may,
/// runs into. Such accesses are the kernel's own fallible accesses (see the
/// `kern_miri_*_fallible` shims); any other access to memory that is not
/// mapped is reported as an access to no allocation, as always.
#[derive(Clone, Copy, Debug)]
pub struct PageFault {
    /// The first address of the access that faults.
    pub vaddr: usize,
    pub cause: PageFaultCause,
    /// Whether the faulting access writes.
    pub write: bool,
}

impl PageFault {
    /// The fault as the `kern_miri_*_fallible` shims describe it to the kernel:
    /// bit 0 is set for a fault, bit 1 if the page was present (the access
    /// broke its protection), bit 2 if the access wrote.
    pub fn flags(&self) -> usize {
        1 | (usize::from(self.cause == PageFaultCause::ReadOnly) << 1) | (usize::from(self.write) << 2)
    }
}

/// The first byte of the `len` bytes at `ptr` that an access faults on, if
/// any, as the CPU translates the access through the current page table (see
/// [`PageTable::translate`]). A pointer with provenance names an interpreter
/// allocation, which never faults; nor does anything without a page table. An
/// address that the page table does not map but the kernel code or the boot
/// linear mapping covers is translated through those, as for every other
/// access (`kernel_vaddr_to_paddr`), so it does not fault either.
pub fn first_page_fault(ptr: Pointer, len: usize, write: bool) -> Option<PageFault> {
    if matches!(ptr.provenance, Some(Provenance::Concrete { .. })) || len == 0 {
        return None;
    }
    let page_table = physical_mem().page_table()?;
    let page_size = page_size();
    let start = ptr.addr().bytes() as usize;
    // An overflowing range is reported by the access itself.
    let end = start.checked_add(len)?;
    let mut page = start - start % page_size;
    while page < end {
        let vaddr = page.max(start);
        match cpu_translate(page_table, vaddr, write) {
            Ok(_) => {}
            Err(PageFaultCause::NotPresent)
                if super::try_kernel_code_vaddr_to_paddr(vaddr)
                    .or_else(|| super::try_boot_pt_vaddr_to_paddr(vaddr))
                    .is_some() => {}
            Err(cause) => return Some(PageFault { vaddr, cause, write }),
        }
        page += page_size;
    }
    None
}

/// [`kernel_copy`] as an instruction that copies byte by byte, reading each
/// byte before writing it (x86 `rep movsb`), may: the copy stops at the first
/// byte whose read or write faults. Returns the number of bytes copied and the
/// fault, if any.
pub fn kernel_copy_fallible<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    dst: Pointer,
    src: Pointer,
    len: usize,
) -> InterpResult<'tcx, (usize, Option<PageFault>)> {
    let offset = |fault: &PageFault, ptr: Pointer| fault.vaddr - ptr.addr().bytes() as usize;
    let fault = match (first_page_fault(src, len, false), first_page_fault(dst, len, true)) {
        // At the same byte the read comes first.
        (Some(read), Some(write)) =>
            Some(if offset(&read, src) <= offset(&write, dst) { read } else { write }),
        (read, write) => read.or(write),
    };
    let done = match &fault {
        Some(fault) => offset(fault, if fault.write { dst } else { src }),
        None => len,
    };
    kernel_copy(this, dst, src, done)?;
    interp_ok((done, fault))
}

/// Fills `len` bytes at `dst` with `value`, as the kernel's `memset` does. The
/// bytes are written as [`kernel_copy`] writes them.
pub fn kernel_fill<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    dst: Pointer,
    value: u8,
    len: usize,
) -> InterpResult<'tcx, ()> {
    let chunk = len.min(page_size());
    if chunk > 0 {
        let kind = MiriMemoryKind::Machine.into();
        let layout = this.layout_of(Ty::new_array(this.tcx.tcx, this.tcx.types.u8, chunk as u64))?;
        let tmp = this.allocate(layout, kind)?;
        this.write_bytes_ptr(tmp.ptr(), std::iter::repeat_n(value, chunk))?;
        let mut filled = 0;
        while filled < len {
            let n = chunk.min(len - filled);
            let at = dst.wrapping_offset(Size::from_bytes(filled as u64), this);
            kernel_copy(this, at, tmp.ptr(), n)?;
            filled += n;
        }
        this.deallocate_ptr(tmp.ptr(), None, kind)?;
    }
    interp_ok(())
}

/// [`kernel_fill`] as an instruction that writes byte by byte (x86 `rep
/// stosb`) does: the fill stops at the first byte whose write faults. Returns
/// the number of bytes written and the fault, if any.
pub fn kernel_fill_fallible<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    dst: Pointer,
    value: u8,
    len: usize,
) -> InterpResult<'tcx, (usize, Option<PageFault>)> {
    let fault = first_page_fault(dst, len, true);
    let done = fault.map_or(len, |fault| fault.vaddr - dst.addr().bytes() as usize);
    kernel_fill(this, dst, value, done)?;
    interp_ok((done, fault))
}

/// [`kernel_atomic_u32`] as an instruction that may fault does it: a
/// compare-exchange writes (x86 `lock cmpxchg` needs a writable page even when
/// the comparison fails), a load only reads. Returns the value read, or the
/// fault.
pub fn kernel_atomic_u32_fallible<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    ptr: Pointer,
    cmpxchg: Option<(u32, u32)>,
) -> InterpResult<'tcx, Result<u32, PageFault>> {
    if let Some(fault) = first_page_fault(ptr, 4, cmpxchg.is_some()) {
        return interp_ok(Err(fault));
    }
    interp_ok(Ok(kernel_atomic_u32(this, ptr, cmpxchg)?))
}

/// Writes the description of `fault` (none if `None`) to the two `usize`s at
/// `out`, as the `kern_miri_*_fallible` shims return it: the faulting address,
/// then [`PageFault::flags`] (0 for no fault).
pub fn write_page_fault<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    out: Pointer,
    fault: Option<PageFault>,
) -> InterpResult<'tcx, ()> {
    let layout = this.machine.layouts.usize;
    let (vaddr, flags) = fault.map_or((0, 0), |fault| (fault.vaddr, fault.flags()));
    let place = this.ptr_to_mplace(out, layout);
    this.write_scalar(Scalar::from_target_usize(vaddr as u64, this), &place)?;
    let place = this.ptr_to_mplace(out.wrapping_offset(layout.size, this), layout);
    this.write_scalar(Scalar::from_target_usize(flags as u64, this), &place)?;
    interp_ok(())
}

pub fn physical_write_bytes<'tcx>(
    paddr: usize,
    bytes: &[u8],
    ecx: &MiriInterpCx<'_>,
) -> InterpResult<'tcx, ()> {
    // Copy `len` bytes out of the Miri allocation `data` into physical
    // memory at `paddr`, then mark them initialized. Generalizes
    // `kern_miri_zero` to arbitrary byte patterns (still only usable
    // on `Untyped` pages, like the zeroing shim).
    let actual_ptr = mirch::paddr_to_mem(paddr);
    unsafe {
        core::ptr::copy_nonoverlapping(bytes.as_ptr(), actual_ptr, bytes.len());
    }
    // Mark the touched bytes initialized in their pages' init-mask
    // shadows; a range may span several pages.
    let page_size = mirch::page_size();
    let mut remaining = bytes.len();
    let mut addr = paddr;
    while remaining > 0 {
        let offset = addr % page_size;
        let chunk = core::cmp::min(remaining, page_size - offset);
        let init_masks = &mut mirch::physical_mem_mut().init_masks;
        let mask_allocation = init_masks.get_mut(&(addr - offset)).unwrap();
        let _ = mask_allocation
            .get_bytes_unchecked_for_overwrite_ptr(ecx, (offset..offset + chunk).into());
        remaining -= chunk;
        addr += chunk;
    }
    interp_ok(())
}

/// Removes the initialization mask for the page at `paddr`.
/// `paddr` is the start of a page.
#[expect(dead_code)]
pub fn remove_init_mask(paddr: usize) {
    let removed = physical_mem_mut().init_masks.remove(&paddr).is_some();
    assert!(removed, "{paddr:#x} has been deallcated, but it's being double freed");
}

/// Checks the page state of the page at `paddr`.
pub fn check_page_state<'tcx>(paddr: usize, page_state: PageState) -> InterpResult<'tcx, ()> {
    let index = paddr / page_size();
    let physical_mem = physical_mem();
    let Some(&current) = physical_mem.page_states.get(index) else {
        throw_ub_format!(
            "Page state UB: current page (paddr=0x{paddr:x}, index={index}) is out of range"
        );
    };
    if current != page_state {
        throw_ub_format!(
            "Page state UB: current page (paddr=0x{paddr:x}, index={index}) state is {current:?}, \
             while the expected should be {page_state:?}"
        );
    }
    interp_ok(())
}

/// Sets the page state of the page at `paddr`.
pub fn set_page_state(paddr: usize, page_state: PageState) {
    let index = paddr / page_size();
    physical_mem_mut().page_states[index] = page_state;
}

/// Sets the root page table of the CPU that executes.
pub fn set_page_table(page_table: PageTable) {
    let mem = physical_mem_mut();
    mem.page_tables.insert(mem.cpu, page_table);
}

/// Gives every CPU a TLB (`[tlb]` in the KMiri config, see `tlb.rs`).
pub fn enable_tlb() {
    physical_mem_mut().tlb = Some(std::cell::RefCell::new(TlbState::default()));
}

/// `page_table.page_walk(vaddr)` as the CPU that executes does it: through its
/// TLB, if the CPUs have one.
pub fn cpu_page_walk(page_table: &PageTable, vaddr: usize) -> Option<usize> {
    let walked = page_table.page_walk(vaddr);
    let mem = physical_mem();
    match &mem.tlb {
        Some(tlb) => tlb.borrow_mut().translate(mem.cpu, page_table, vaddr, false, walked),
        None => walked,
    }
}

/// `page_table.translate(vaddr, write)` as the CPU that executes does it:
/// through its TLB, if the CPUs have one.
fn cpu_translate(
    page_table: &PageTable,
    vaddr: usize,
    write: bool,
) -> Result<usize, PageFaultCause> {
    let walked = page_table.translate(vaddr, write);
    let mem = physical_mem();
    let Some(tlb) = &mem.tlb else { return walked };
    match tlb.borrow_mut().translate(mem.cpu, page_table, vaddr, write, walked.ok()) {
        Some(paddr) => Ok(paddr),
        None => walked,
    }
}

/// Drops what the TLB of the CPU that executes holds for the page at `vaddr`.
pub fn tlb_flush_addr(vaddr: usize) {
    let mem = physical_mem();
    if let Some(tlb) = &mem.tlb {
        tlb.borrow_mut().flush_addr(mem.cpu, vaddr);
    }
}

/// Drops what the TLB of the CPU that executes holds; the entries of global
/// pages only with `global`.
pub fn tlb_flush_all(global: bool) {
    let mem = physical_mem();
    if let Some(tlb) = &mem.tlb {
        tlb.borrow_mut().flush_all(mem.cpu, global);
    }
}

/// Reports an access through a stale TLB entry, if one happened since the last
/// call (see `tlb.rs`): Undefined Behavior if the frame it reached was freed
/// after the CPU cached the entry, else a warning.
pub fn check_stale_tlb_use<'tcx>(machine: &MiriMachine<'tcx>) -> InterpResult<'tcx> {
    let Some(tlb) = &physical_mem().tlb else { return interp_ok(()) };
    let Some(stale) = tlb.borrow_mut().take_stale() else { return interp_ok(()) };
    let StaleTlbUse { cpu, vaddr, paddr, now, frame_freed } = stale;
    if frame_freed {
        let now = match now {
            Some(now) => format!("maps the address to {now:#x}"),
            None => "does not map the address".to_string(),
        };
        throw_ub_format!(
            "access through a stale TLB entry: CPU {cpu} translates {vaddr:#x} to {paddr:#x}, in a frame that was freed after the CPU cached the translation; its page table now {now}"
        );
    }
    machine.emit_diagnostic(NonHaltingDiagnostic::StaleTlbEntry { cpu, vaddr, paddr, now });
    interp_ok(())
}

/// Makes `cpu` the CPU that executes: its page table translates the accesses
/// from now on.
pub fn set_executing_cpu(cpu: usize) {
    physical_mem_mut().cpu = cpu;
}

/// CPU `cpu` starts with the root page table of the CPU that executes, the one
/// that starts it.
pub fn inherit_page_table(cpu: usize) {
    let mem = physical_mem_mut();
    if let Some(root_paddr) = mem.page_table().map(PageTable::root_paddr) {
        mem.page_tables.insert(cpu, PageTable::new(root_paddr));
    }
}

/// Walks the page table to find the physical address corresponding to the given virtual address.
///
///  If the page table is not set, it calls the provided function and return the result.
pub fn page_walk_or<F>(vaddr: usize, func: F) -> Option<usize>
where
    F: FnOnce() -> usize,
{
    if let Some(page_table) = physical_mem().page_table() {
        cpu_page_walk(page_table, vaddr)
    } else {
        Some(func())
    }
}

/// Inserts an initialization mask for the page at `paddr`.
/// Currently, only be called in the kern_miri_alloc_pages shim.
pub fn insert_init_mask(this: &MiriInterpCx<'_>, paddr: usize, params: MiriAllocParams) {
    unsafe {
        let layout = Layout::from_size_align_unchecked(page_size(), 1);
        let mut allocation = create_allocation_at(paddr, layout, params);
        allocation.write_uninit(this, (0..page_size()).into());

        physical_mem_mut().init_masks.insert(paddr, allocation);
    }
}

pub struct PhysicalMemory {
    pub mem: *mut u8,
    /// The host file that holds the bytes of `mem` (a memfd mapped shared), so
    /// that the host can map a frame a second time at another address; -1 if
    /// `mem` is plain host memory (see `map_buffer`).
    pub mem_fd: i32,
    /// The machine's firmware memory map entries.
    pub memory_map: Vec<super::MemoryMapEntry>,
    pub page_states: Vec<PageState>,
    pub init_masks: BTreeMap<usize, Allocation<Provenance, (), MiriAllocBytes>>,
    /// Allocations that stand for free slab slots rather than for heap
    /// objects; see `lazy_alloc_typed_slot_allocation`.
    pub free_slab_slots: BTreeSet<AllocId>,
    /// The root page table of each CPU that has one, by CPU: every CPU has its
    /// own root register (CR3 on x86-64).
    page_tables: BTreeMap<usize, PageTable>,
    /// The CPU that executes.
    cpu: usize,
    /// The TLBs of the CPUs, if they have one (`enable_tlb`).
    tlb: Option<std::cell::RefCell<TlbState>>,
    /// For each physical address of untyped memory that an atomic access
    /// (`kernel_atomic_u32`) has written, the clock its writers released, so
    /// that later atomic accesses there synchronize with them as on hardware.
    pub untyped_atomic_clocks: BTreeMap<u64, VClock>,
}

impl PhysicalMemory {
    pub const fn empty() -> Self {
        Self {
            mem: std::ptr::null_mut(),
            mem_fd: -1,
            memory_map: Vec::new(),
            page_states: Vec::new(),
            init_masks: BTreeMap::new(),
            free_slab_slots: BTreeSet::new(),
            page_tables: BTreeMap::new(),
            cpu: 0,
            tlb: None,
            untyped_atomic_clocks: BTreeMap::new(),
        }
    }

    /// The root page table of the CPU that executes, if it has one.
    pub fn page_table(&self) -> Option<&PageTable> {
        self.page_tables.get(&self.cpu)
    }

    pub fn mem_buffer_layout() -> Layout {
        Layout::from_size_align(total_mem_size(), page_size()).unwrap()
    }

    /// The bytes of the simulated physical memory, zeroed, and the host file
    /// that holds them. On Linux they live in a memfd mapped shared, so that
    /// a frame can be mapped once more elsewhere on the host and both
    /// mappings show the same bytes, as a page mapped at two virtual
    /// addresses does on the machine. Elsewhere, or if the host refuses, they
    /// are plain host memory (file -1).
    fn map_buffer() -> (*mut u8, i32) {
        #[cfg(target_os = "linux")]
        // SAFETY: a fresh file, sized and mapped as a whole; every failure is
        // checked before the mapping is used.
        unsafe {
            let fd = libc::memfd_create(c"kmiri-physical-memory".as_ptr(), libc::MFD_CLOEXEC);
            if fd >= 0 {
                let len = total_mem_size();
                if libc::ftruncate(fd, len as libc::off_t) == 0 {
                    let mem = libc::mmap(
                        std::ptr::null_mut(),
                        len,
                        libc::PROT_READ | libc::PROT_WRITE,
                        libc::MAP_SHARED,
                        fd,
                        0,
                    );
                    if mem != libc::MAP_FAILED {
                        return (mem.cast(), fd);
                    }
                }
                libc::close(fd);
            }
        }
        // SAFETY: the layout has a nonzero size.
        (unsafe { std::alloc::alloc_zeroed(Self::mem_buffer_layout()) }, -1)
    }

    /// Frees what `map_buffer` returned.
    ///
    /// # Safety
    /// `mem` and `fd` come from `map_buffer`, and nothing uses `mem` any more.
    unsafe fn unmap_buffer(mem: *mut u8, fd: i32) {
        if fd < 0 {
            unsafe { std::alloc::dealloc(mem, Self::mem_buffer_layout()) };
            return;
        }
        #[cfg(target_os = "linux")]
        unsafe {
            libc::munmap(mem.cast(), total_mem_size());
            libc::close(fd);
        }
    }

    pub fn new(
        config: PhysConfig,
        page_table_enabled: bool,
        memory_map: Vec<super::MemoryMapEntry>,
    ) -> Self {
        super::config::init(config);
        let (mem, mem_fd) = Self::map_buffer();

        let page_states = if page_table_enabled {
            let mut states = vec![PageState::NonRam; total_page_num()];
            let page = page_size() as u64;
            for entry in &memory_map {
                if entry.kind == super::MemoryMapKind::Usable {
                    let start = (entry.base / page) as usize;
                    let end = ((entry.base + entry.len) / page) as usize;
                    let end = end.min(states.len());
                    for s in &mut states[start..end] {
                        *s = PageState::Unused;
                    }
                }
            }
            states
        } else {
            vec![]
        };

        Self {
            mem,
            mem_fd,
            memory_map,
            page_states,
            init_masks: BTreeMap::new(),
            free_slab_slots: BTreeSet::new(),
            page_tables: BTreeMap::new(),
            cpu: 0,
            tlb: None,
            untyped_atomic_clocks: BTreeMap::new(),
        }
    }
}

impl PhysicalMemory {
    pub fn remove_init_mask(&mut self, paddr: usize) {
        self.init_masks.remove(&paddr);
    }

    #[expect(unused)]
    pub fn page_state_matches(&self, paddr: usize, page_state: PageState) -> InterpResult<'_, ()> {
        let index = paddr / page_size();
        let Some(&current) = self.page_states.get(index) else {
            throw_ub_format!(
                "Page state UB: current page (paddr=0x{paddr:x}, index={index}) is out of range"
            );
        };
        if current != page_state {
            throw_ub_format!("Page state UB: current page state is {current:?}");
        }
        interp_ok(())
    }

    pub fn set_page_state(&mut self, paddr: usize, page_state: PageState) {
        let index = paddr / page_size();
        self.page_states[index] = page_state;
    }
}

/// Additional state settings for the physical pages maintained by Miri.
/// Initially, all pages are set to `Unused`.
/// PageState transformation:
/// `Unused` --allocate--> `Untyped` --retype, or a block is born--> `Typed`.
/// `Typed` --the block ends--> `Untyped`.
/// `Untyped`/`Typed` --deallocate--> `Unused`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PageState {
    /// Physical address not backed by RAM (firmware hole or reserved non-RAM region).
    NonRam,
    Unused,
    Untyped,
    /// Page type means what the page is used for.
    /// Slot size means the slot element is the page has the size and alignment.
    Typed {
        page_type: TypedKind,
        slot_size: usize,
    },
}

#[repr(usize)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum TypedKind {
    Slab = 1,
    PageTable = 2,
    Stack = 3,
    Interpreter = 4,
    /// A copy of the CPU-local section, made by `kern_miri_copy_cpu_local_section`.
    CpuLocalCopy = 5,
    /// The page is part of a block that `kern_miri_pool_born` made a pool: one
    /// allocation that spans the pages of the block.
    Pool = 6,
}

impl TypedKind {
    pub fn from_usize(value: usize) -> Option<Self> {
        match value {
            1 => Some(TypedKind::Slab),
            2 => Some(TypedKind::PageTable),
            3 => Some(TypedKind::Stack),
            4 => Some(TypedKind::Interpreter),
            _ => None,
        }
    }
}

/// Whether an access of `len` bytes through `ptr` lands on untyped pages: the
/// pointer has no allocation's provenance, an access through a pointer cast
/// from its address would find no allocation, and the address maps to an
/// untyped page.
fn on_untyped_page<'tcx>(this: &MiriInterpCx<'tcx>, ptr: Pointer, len: usize) -> bool {
    if matches!(ptr.provenance, Some(Provenance::Concrete { .. }))
        || len == 0
        || physical_mem().page_states.is_empty()
        || this.machine.alloc_addresses.borrow().provenance_mode == ProvenanceMode::Strict
    {
        // With strict provenance an address cannot name memory at all.
        return false;
    }
    let wildcard = Pointer::new(Some(Provenance::Wildcard), ptr.addr());
    if this.ptr_try_get_alloc_id(wildcard, len as i64).is_ok() {
        return false;
    }
    let Some(paddr) = this.kernel_vaddr_to_paddr(ptr.addr().bytes()) else {
        return false;
    };
    physical_mem().page_states.get(paddr as usize / page_size()) == Some(&PageState::Untyped)
}

/// Performs the volatile intrinsic `instance` if it is a copy
/// (`volatile_copy_memory`, the kernel's `memcpy`: `kernel_copy`), or if its
/// pointer lands on untyped
/// pages (see `on_untyped_page`), and returns whether it did. Such pages hold
/// raw bytes, not an interpreter allocation, so the access goes through
/// `kernel_copy` with a temporary allocation on the other side: the
/// initialization state moves byte by byte, pointer provenance does not (raw
/// bytes cannot hold it), and a range that leaves the untyped pages is reported
/// by `kernel_copy`. Reading uninitialized bytes into a typed value is then
/// reported when the value is copied out, as for any other load.
pub fn volatile_on_untyped<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    instance: ty::Instance<'tcx>,
    args: &[OpTy<'tcx>],
    dest: &PlaceTy<'tcx>,
) -> InterpResult<'tcx, bool> {
    let kind = MiriMemoryKind::Machine.into();
    let name = this.tcx.item_name(instance.def_id());
    match name.as_str() {
        name @ ("volatile_load" | "unaligned_volatile_load") => {
            let [ptr] = args else { return interp_ok(false) };
            let ptr = this.read_pointer(ptr)?;
            if !on_untyped_page(this, ptr, dest.layout.size.bytes_usize()) {
                return interp_ok(false);
            }
            if name == "volatile_load" {
                this.check_ptr_align(ptr, dest.layout.align)?;
            }
            let tmp = this.allocate(dest.layout, kind)?;
            kernel_copy(this, tmp.ptr(), ptr, dest.layout.size.bytes_usize())?;
            this.copy_op(&tmp, dest)?;
            this.deallocate_ptr(tmp.ptr(), None, kind)?;
        }
        name @ ("volatile_store" | "unaligned_volatile_store") => {
            let [ptr, val] = args else { return interp_ok(false) };
            let ptr = this.read_pointer(ptr)?;
            if !on_untyped_page(this, ptr, val.layout.size.bytes_usize()) {
                return interp_ok(false);
            }
            if name == "volatile_store" {
                this.check_ptr_align(ptr, val.layout.align)?;
            }
            let tmp = this.allocate(val.layout, kind)?;
            this.copy_op(val, &tmp)?;
            kernel_copy(this, ptr, tmp.ptr(), val.layout.size.bytes_usize())?;
            this.deallocate_ptr(tmp.ptr(), None, kind)?;
        }
        // The kernel's `memcpy`, between memory of any kind.
        "volatile_copy_memory" => {
            let [dst, src, count] = args else { return interp_ok(false) };
            let layout = this.layout_of(instance.args.type_at(0))?;
            let dst = this.read_pointer(dst)?;
            let src = this.read_pointer(src)?;
            let count = this.read_target_usize(count)?;
            let Some(len) = layout.size.bytes().checked_mul(count) else {
                throw_ub_format!("overflow computing total size of `volatile_copy_memory`");
            };
            this.check_ptr_align(dst, layout.align)?;
            this.check_ptr_align(src, layout.align)?;
            kernel_copy(this, dst, src, usize::try_from(len).unwrap())?;
        }
        "volatile_set_memory" => {
            let [ptr, byte, count] = args else { return interp_ok(false) };
            let layout = this.layout_of(instance.args.type_at(0))?;
            let ptr = this.read_pointer(ptr)?;
            let byte = this.read_scalar(byte)?.to_u8()?;
            let count = this.read_target_usize(count)?;
            let Some(len) = layout.size.bytes().checked_mul(count) else {
                throw_ub_format!("overflow computing total size of `volatile_set_memory`");
            };
            let len = usize::try_from(len).unwrap();
            if !on_untyped_page(this, ptr, len) {
                return interp_ok(false);
            }
            this.check_ptr_align(ptr, layout.align)?;
            // Bound the temporary buffer before allocating it (`kernel_copy`
            // would reject the length only afterwards).
            if len > total_mem_size() {
                throw_unsup_format!("volatile_set_memory larger than physical memory");
            }
            let size = Size::from_bytes(len as u64);
            let tmp: Pointer = this.allocate_ptr(size, Align::ONE, kind, AllocInit::Uninit)?.into();
            this.write_bytes_ptr(tmp, std::iter::repeat_n(byte, len))?;
            kernel_copy(this, ptr, tmp, len)?;
            this.deallocate_ptr(tmp, None, kind)?;
        }
        _ => return interp_ok(false),
    }
    interp_ok(true)
}

/// Performs a sequentially consistent atomic load (`cmpxchg` is `None`) or
/// compare-exchange (`Some((expected, new))`) of the `u32` at `ptr`, as one
/// step of the machine, and returns the value read.
///
/// If `ptr` names an interpreter allocation (by its provenance, or because an
/// access through a pointer cast from its address would find one), this is an
/// ordinary atomic access, with Miri's checks for it (bounds, alignment, data
/// races, and the aliasing model as far as the pointer's provenance allows).
/// Otherwise, if the four bytes lie on untyped pages, they are read (and
/// possibly written) through `kernel_copy`, like a volatile access there: the
/// value must be initialized, and no data race is checked on raw bytes, as for
/// any other access to untyped pages. The access still synchronizes like a
/// sequentially consistent one: it acquires what earlier successful
/// compare-exchanges of that physical address released, and a successful
/// compare-exchange releases into it. Clocks are kept when a page is freed, so a
/// reused page may synchronize more than on hardware; that can hide a data race
/// but never report one that is not there.
pub fn kernel_atomic_u32<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    ptr: Pointer,
    cmpxchg: Option<(u32, u32)>,
) -> InterpResult<'tcx, u32> {
    let layout = this.machine.layouts.u32;
    if on_untyped_page(this, ptr, 4) {
        this.check_ptr_align(ptr, layout.align)?;
        let paddr = this.kernel_vaddr_to_paddr(ptr.addr().bytes()).unwrap();
        if let Some(clock) = physical_mem().untyped_atomic_clocks.get(&paddr).cloned() {
            this.acquire_clock(&clock)?;
        }
        let kind = MiriMemoryKind::Machine.into();
        let tmp = this.allocate(layout, kind)?;
        kernel_copy(this, tmp.ptr(), ptr, 4)?;
        let current = this.read_scalar(&tmp)?.to_u32()?;
        if let Some((expected, new)) = cmpxchg
            && current == expected
        {
            this.write_scalar(Scalar::from_u32(new), &tmp)?;
            kernel_copy(this, ptr, tmp.ptr(), 4)?;
            // A read-modify-write continues the release sequence: join, not replace.
            this.release_clock(|clock| {
                physical_mem_mut().untyped_atomic_clocks.entry(paddr).or_default().join(clock)
            })?;
        }
        this.deallocate_ptr(tmp.ptr(), None, kind)?;
        return interp_ok(current);
    }
    let ptr = if let Some(Provenance::Concrete { .. }) = ptr.provenance {
        ptr
    } else {
        Pointer::new(Some(Provenance::Wildcard), ptr.addr())
    };
    let place = this.ptr_to_mplace(ptr, layout);
    let current = match cmpxchg {
        None => this.read_scalar_atomic(&place, AtomicReadOrd::SeqCst)?,
        Some((expected, new)) => {
            let expected = ImmTy::from_scalar(Scalar::from_u32(expected), layout);
            this.atomic_compare_exchange(
                &place,
                &expected,
                Scalar::from_u32(new),
                AtomicRwOrd::SeqCst,
                AtomicReadOrd::SeqCst,
                false,
            )?
            .0
        }
    };
    interp_ok(current.to_u32()?)
}

/// The physical address outside RAM that the kernel virtual address `vaddr`
/// maps to through the current page table, if it maps to one.
pub fn outside_ram_paddr(vaddr: usize) -> Option<usize> {
    let page_table = physical_mem().page_table()?;
    cpu_page_walk(page_table, vaddr).filter(|&paddr| !is_ram_paddr(paddr))
}
