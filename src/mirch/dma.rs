//! Accesses that a device makes to RAM by physical address (DMA).
//!
//! A device reaches memory by physical address, not through a Rust pointer.
//! Whatever lies there is accessed as through a pointer cast from that address,
//! with all the checks of such an access: an interpreter allocation (a static,
//! a heap object, a stack) under its mutability, bounds, aliasing model and
//! data race detector, and untyped pages as raw bytes (`kernel_copy`). So a
//! device write to an immutable static is reported as a write to read-only
//! memory, as a CPU write would be.
//!
//! What a device may touch is what the kernel handed to devices:
//! `kern_miri_dma_map(ptr, len, direction)`, until
//! `kern_miri_dma_unmap(ptr, len)`. An access outside that, or against the
//! direction (0: the device reads, 1: the device writes, 2: both), is
//! undefined behavior. The provenance of `ptr` is exposed then, as that of a
//! pointer passed to native code is, and the device's access is one through
//! an address with no provenance.
//!
//! A kernel whose port does not announce what it hands over never calls
//! `kern_miri_dma_map`. For it a device may access all of RAM, and each
//! allocation that the device touches is first exposed (with its root tag)
//! and stays exposed.
//!
//! # Data races
//!
//! To the kernel that announces what it hands over, the devices are a party
//! to data races, apart from every thread (all devices are one party). What
//! they read and write in an interpreter allocation is an access of theirs,
//! and an access of a thread to the same bytes that is not ordered with it is
//! a data race. These order the two:
//!
//! - handing memory over, and a store to a register of a device that does
//!   DMA: what the thread did before happens before what the devices do from
//!   then on;
//! - taking memory back, a load from a register of such a device, and an
//!   interrupt that the CPU takes: what the devices did before happens before
//!   what the thread does from then on;
//! - a volatile or an atomic access to memory that is handed over: both, the
//!   second after the access. Memory that a device may change is accessed
//!   this way, so such an access never races with the devices; an access of
//!   another kind does unless one of the above came between.
//!
//! This orders more than hardware does (a device works on after it sent an
//! interrupt, and one device is not another), which can hide a data race but
//! never reports one that is not there. Untyped pages are not checked for
//! data races, so rings and buffers there are not affected. A device's own
//! memory (`device_memory_write`) changes with the store that makes it
//! change, as a register does: the access is the thread's.
//!
//! To a kernel that does not announce what it hands over, a device's access
//! is made on the CPU thread that is active when the device acts.

use rustc_abi::{Align, Size};
use rustc_middle::mir::interpret::{AllocInit, alloc_range};
use rustc_middle::ty;

use super::config::{boot_pt_linear_mapping_base_vaddr, total_mem_size};
use super::physical_mem::kernel_copy;
use crate::*;

/// Writes `bytes` to RAM at physical address `paddr`, as a device does.
pub fn device_write<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    paddr: u64,
    bytes: &[u8],
) -> InterpResult<'tcx> {
    dma(this, |this| {
        this.set_devices_act(true);
        check_mapped(this, paddr, bytes.len(), true)?;
        let pieces = pieces(this, paddr, bytes.len(), Memory::Ram)?;
        write_pieces(this, pieces, bytes)
    })
}

/// Runs `access`, a DMA access. If it fails, `in_dma` stays set, and the error
/// report names the device (`MiriMachine::device_acting_note`).
fn dma<'tcx, T>(
    this: &mut MiriInterpCx<'tcx>,
    access: impl FnOnce(&mut MiriInterpCx<'tcx>) -> InterpResult<'tcx, T>,
) -> InterpResult<'tcx, T> {
    this.machine.in_dma = true;
    let value = access(this)?;
    this.machine.in_dma = false;
    this.set_devices_act(false);
    interp_ok(value)
}

/// Writes `bytes` at physical address `paddr` to memory of a device's own,
/// as the device does: the array of a flash (`pflash_cfi01.rs`), which a
/// `[[kalloc]]` region of the KMiri config holds. The write is made and
/// checked as `device_write` makes and checks one to RAM.
pub fn device_memory_write<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    paddr: u64,
    bytes: &[u8],
) -> InterpResult<'tcx> {
    dma(this, |this| {
        let pieces = pieces(this, paddr, bytes.len(), Memory::Device)?;
        write_pieces(this, pieces, bytes)
    })
}

fn write_pieces<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    pieces: Vec<(u64, usize)>,
    bytes: &[u8],
) -> InterpResult<'tcx> {
    let kind = MiriMemoryKind::Machine.into();
    let mut done = 0;
    for (start, len) in pieces {
        let size = Size::from_bytes(len as u64);
        let tmp: Pointer = this.allocate_ptr(size, Align::ONE, kind, AllocInit::Uninit)?.into();
        this.write_bytes_ptr(tmp, bytes[done..done + len].iter().copied())?;
        kernel_copy(this, device_ptr(start), tmp, len)?;
        this.deallocate_ptr(tmp, None, kind)?;
        done += len;
    }
    interp_ok(())
}

/// Reads `len` bytes of RAM at physical address `paddr`, as a device does.
///
/// Uninitialized bytes are not supported: the device would see arbitrary
/// values, which KMiri cannot give it.
pub fn device_read<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    paddr: u64,
    len: usize,
) -> InterpResult<'tcx, Vec<u8>> {
    dma(this, |this| {
        this.set_devices_act(true);
        check_mapped(this, paddr, len, false)?;
        let pieces = pieces(this, paddr, len, Memory::Ram)?;
        read_pieces(this, pieces, len)
    })
}

/// Reads `len` bytes at physical address `paddr` of memory of a device's own,
/// as `device_memory_write` writes it.
pub fn device_memory_read<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    paddr: u64,
    len: usize,
) -> InterpResult<'tcx, Vec<u8>> {
    dma(this, |this| {
        let pieces = pieces(this, paddr, len, Memory::Device)?;
        read_pieces(this, pieces, len)
    })
}

fn read_pieces<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    pieces: Vec<(u64, usize)>,
    len: usize,
) -> InterpResult<'tcx, Vec<u8>> {
    let kind = MiriMemoryKind::Machine.into();
    let mut out = Vec::with_capacity(len);
    for (start, len) in pieces {
        let size = Size::from_bytes(len as u64);
        let tmp: Pointer = this.allocate_ptr(size, Align::ONE, kind, AllocInit::Uninit)?.into();
        kernel_copy(this, tmp, device_ptr(start), len)?;
        let (alloc_id, _, _) = this.ptr_get_alloc_id(tmp, 0)?;
        let alloc = this.get_alloc_raw(alloc_id)?;
        let range = alloc_range(Size::ZERO, size);
        let init = alloc.init_mask().is_range_initialized(range).is_ok();
        let bytes = alloc.get_bytes_unchecked(range).to_vec();
        this.deallocate_ptr(tmp, None, kind)?;
        if !init {
            throw_unsup_format!(
                "a device read uninitialized memory in {len} bytes at physical address {start:#x}"
            );
        }
        out.extend(bytes);
    }
    interp_ok(out)
}

/// The kernel's linear mapping of `paddr` (`paddr` itself on a machine without
/// page tables), as an address with no provenance:
/// the access finds whatever is there, as an access through a pointer cast
/// from that address does.
fn device_ptr(paddr: u64) -> Pointer {
    let vaddr = boot_pt_linear_mapping_base_vaddr() as u64 + paddr;
    Pointer::new(Some(Provenance::Wildcard), Size::from_bytes(vaddr))
}

/// A range of virtual memory that the kernel handed to devices.
struct DmaMapping {
    vaddr: u64,
    len: u64,
    /// The physical memory under it when it was handed over, as ranges
    /// `(start, end)`.
    frames: Vec<(u64, u64)>,
    /// Whether a device may read it.
    read: bool,
    /// Whether a device may write it.
    write: bool,
}

/// What the kernel handed to devices (`kern_miri_dma_map`).
#[derive(Default)]
pub struct DmaMappings {
    /// The mappings not taken back yet.
    live: Vec<DmaMapping>,
    /// Whether the kernel ever handed memory over. Until it does, a device
    /// may access all of RAM.
    used: bool,
}

/// `kern_miri_dma_map(ptr, len, direction)`: the kernel hands the `len` bytes
/// at `ptr` to devices, to read (`direction` 0), to write (1) or both (2).
pub fn dma_map<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    ptr: Pointer,
    len: u64,
    direction: u64,
) -> InterpResult<'tcx> {
    let (read, write) = match direction {
        0 => (true, false),
        1 => (false, true),
        2 => (true, true),
        _ =>
            throw_unsup_format!(
                "`kern_miri_dma_map`: direction {direction} is not 0 (the device reads), 1 (the device writes) or 2 (both)"
            ),
    };
    let vaddr = ptr.addr().bytes();
    let Some(end) = vaddr.checked_add(len) else {
        throw_ub_format!("`kern_miri_dma_map`: {len} bytes at {vaddr:#x} wrap around");
    };
    let page = super::page_size() as u64;
    let mut frames: Vec<(u64, u64)> = Vec::new();
    let mut at = vaddr;
    while at < end {
        let next = (at - at % page + page).min(end);
        let v = at as usize;
        let linear = || {
            super::try_kernel_code_vaddr_to_paddr(v)
                .or_else(|| super::try_boot_pt_vaddr_to_paddr(v))
        };
        // Not through the TLB: the CPU accesses nothing here.
        let paddr = match super::physical_mem().page_table() {
            Some(table) => table.page_walk(v).or_else(linear),
            None => Some(linear().unwrap_or(v)),
        };
        let Some(paddr) = paddr else {
            throw_ub_format!("`kern_miri_dma_map`: no physical memory is mapped at {at:#x}");
        };
        let paddr = paddr as u64;
        match frames.last_mut() {
            Some(last) if last.1 == paddr => last.1 = paddr + (next - at),
            _ => frames.push((paddr, paddr + (next - at))),
        }
        at = next;
    }
    if let Some(provenance) = ptr.provenance {
        this.expose_provenance(provenance)?;
    }
    let mappings = &mut this.machine.dma_mappings;
    mappings.used = true;
    mappings.live.push(DmaMapping { vaddr, len, frames, read, write });
    this.thread_to_devices(true);
    interp_ok(())
}

/// `kern_miri_dma_unmap(ptr, len)`: the kernel takes back what one
/// `kern_miri_dma_map(ptr, len, _)` handed to devices.
pub fn dma_unmap<'tcx>(this: &mut MiriInterpCx<'tcx>, ptr: Pointer, len: u64) -> InterpResult<'tcx> {
    let vaddr = ptr.addr().bytes();
    let live = &mut this.machine.dma_mappings.live;
    let Some(index) = live.iter().rposition(|m| m.vaddr == vaddr && m.len == len) else {
        throw_ub_format!(
            "`kern_miri_dma_unmap`: the {len} bytes at {vaddr:#x} are not handed to devices (`kern_miri_dma_map`)"
        );
    };
    live.swap_remove(index);
    this.devices_to_thread();
    interp_ok(())
}

/// Whether some of the `len` bytes at `offset` in the interpreter allocation
/// `alloc_id` are handed to devices.
pub fn handed_over(this: &MiriInterpCx<'_>, alloc_id: AllocId, offset: u64, len: u64) -> bool {
    let live = &this.machine.dma_mappings.live;
    if live.is_empty() || len == 0 {
        return false;
    }
    let Some(&base) = this.machine.alloc_addresses.borrow().base_paddr.get(&alloc_id) else {
        return false;
    };
    let start = base + offset;
    let end = start.saturating_add(len);
    live.iter().any(|m| m.frames.iter().any(|&(from, to)| from < end && start < to))
}

/// Whether `instance` is a volatile access (`volatile_load`, `volatile_store`,
/// their unaligned forms, `volatile_copy_memory`) by a thread to bytes of an
/// interpreter allocation that are handed to devices.
pub fn volatile_handed_over<'tcx>(
    this: &MiriInterpCx<'tcx>,
    instance: ty::Instance<'tcx>,
    args: &[OpTy<'tcx>],
    dest: &PlaceTy<'tcx>,
) -> InterpResult<'tcx, bool> {
    if this.machine.dma_mappings.live.is_empty() || !this.devices_apart() {
        return interp_ok(false);
    }
    let name = this.tcx.item_name(instance.def_id());
    let accesses: Vec<(Pointer, u64)> = match (name.as_str(), args) {
        ("volatile_load" | "unaligned_volatile_load", [ptr]) =>
            vec![(this.read_pointer(ptr)?, dest.layout.size.bytes())],
        ("volatile_store" | "unaligned_volatile_store", [ptr, val]) =>
            vec![(this.read_pointer(ptr)?, val.layout.size.bytes())],
        ("volatile_copy_memory", [dst, src, count]) => {
            let size = this.layout_of(instance.args.type_at(0))?.size.bytes();
            let len = size.saturating_mul(this.read_target_usize(count)?);
            vec![(this.read_pointer(dst)?, len), (this.read_pointer(src)?, len)]
        }
        _ => return interp_ok(false),
    };
    interp_ok(accesses.into_iter().any(|(ptr, len)| {
        this.ptr_try_get_alloc_id(ptr, 0)
            .is_ok_and(|(alloc_id, offset, _)| handed_over(this, alloc_id, offset.bytes(), len))
    }))
}

/// Checks that the kernel handed all of the `len` bytes at physical address
/// `paddr` to devices, to write if `write` and to read otherwise. A kernel
/// that never handed anything over is not checked (`DmaMappings::used`).
fn check_mapped<'tcx>(
    this: &MiriInterpCx<'tcx>,
    paddr: u64,
    len: usize,
    write: bool,
) -> InterpResult<'tcx> {
    let mappings = &this.machine.dma_mappings;
    if !mappings.used || len == 0 {
        return interp_ok(());
    }
    let end = paddr.saturating_add(len as u64);
    let mut ranges: Vec<(u64, u64)> = mappings
        .live
        .iter()
        .filter(|m| if write { m.write } else { m.read })
        .flat_map(|m| m.frames.iter().copied())
        .filter(|&(start, range_end)| start < end && paddr < range_end)
        .collect();
    ranges.sort_unstable();
    let mut covered = paddr;
    for (start, range_end) in ranges {
        if start > covered {
            break;
        }
        covered = covered.max(range_end);
    }
    if covered < end {
        let (did, what) = if write { ("wrote", "write") } else { ("read", "read") };
        throw_ub_format!(
            "a device {did} {len} bytes at physical address {paddr:#x}, but the kernel has not handed the byte at {covered:#x} to devices to {what} (`kern_miri_dma_map`)"
        );
    }
    interp_ok(())
}

/// Splits the `len` bytes at `paddr` at the bounds of the interpreter
/// allocations there (each piece is one allocation or lies outside all of
/// them), after exposing those allocations.
/// What a device accesses.
#[derive(Clone, Copy, PartialEq)]
enum Memory {
    /// RAM.
    Ram,
    /// Memory of its own, outside RAM, which one interpreter allocation holds.
    Device,
}

/// Whether an allocation of the interpreter holds a byte of physical memory in
/// `[paddr, end)`.
pub fn overlaps_allocation(this: &MiriInterpCx<'_>, paddr: u64, end: u64) -> bool {
    let candidates: Vec<(u64, AllocId)> = {
        let state = this.machine.alloc_addresses.borrow();
        let map = &state.int_to_ptr_map;
        let first = map.partition_point(|(base, _)| *base < paddr);
        let last = map.partition_point(|(base, _)| *base < end);
        map.range_to_vec(first.saturating_sub(1)..last)
    };
    candidates
        .into_iter()
        .any(|(base, alloc_id)| base + this.get_alloc_info(alloc_id).size.bytes() > paddr)
}

fn pieces<'tcx>(
    this: &MiriInterpCx<'tcx>,
    paddr: u64,
    len: usize,
    memory: Memory,
) -> InterpResult<'tcx, Vec<(u64, usize)>> {
    let Some(end) = paddr.checked_add(len as u64).filter(|&end| {
        end <= total_mem_size() as u64
            && (memory == Memory::Device || super::is_ram_range(paddr as usize, len))
    }) else {
        throw_unsup_format!(
            "a device accessed {len} bytes at physical address {paddr:#x}, outside RAM"
        );
    };
    let candidates: Vec<(u64, AllocId)> = {
        let state = this.machine.alloc_addresses.borrow();
        let map = &state.int_to_ptr_map;
        let first = map.partition_point(|(base, _)| *base < paddr);
        let last = map.partition_point(|(base, _)| *base < end);
        map.range_to_vec(first.saturating_sub(1)..last)
    };
    if memory == Memory::Device
        && !candidates.iter().any(|&(base, alloc_id)| {
            base <= paddr && end <= base + this.get_alloc_info(alloc_id).size.bytes()
        })
    {
        throw_unsup_format!(
            "a device accessed {len} bytes of its memory at physical address {paddr:#x}, which no `[[kalloc]]` region holds"
        );
    }
    let mut cuts = vec![paddr, end];
    for (base, alloc_id) in candidates {
        let size = this.get_alloc_info(alloc_id).size.bytes();
        if size == 0 || base + size <= paddr {
            continue;
        }
        // The kernel that announces what it hands over exposed it then.
        if memory == Memory::Device || !this.machine.dma_mappings.used {
            crate::alloc_addresses::expose_allocation(paddr as usize, alloc_id, this);
        }
        cuts.extend([base, base + size].into_iter().filter(|&cut| paddr < cut && cut < end));
    }
    cuts.sort_unstable();
    cuts.dedup();
    interp_ok(cuts.windows(2).map(|w| (w[0], (w[1] - w[0]) as usize)).collect())
}
