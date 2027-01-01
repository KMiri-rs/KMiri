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
//! `kern_miri_dma_map(daddr, ptr, len, direction)` gives them the `len` bytes
//! at `ptr` under the device address `daddr`, until
//! `kern_miri_dma_unmap(daddr, len)`. `direction` is 0 (the device reads), 1
//! (the device writes) or 2 (both). The provenance of `ptr` is exposed then, as
//! that of a pointer passed to native code is, and the device's access is one
//! through an address with no provenance. What a device address is depends on
//! the machine (`dma_translation` in `kmiri.toml`):
//!
//! - Without address translation (the default) it is a physical address, so
//!   `daddr` is that of `ptr`, and a device reaches all of RAM. Its access is
//!   checked as any access to that memory first; if it passes, an access to
//!   memory that the kernel did not hand over, or against the direction, is a
//!   violation of the machine's rules. (So a write to an immutable static is
//!   reported as that, handed over or not.)
//! - With address translation (an IOMMU) the kernel chooses `daddr`, and a
//!   device reaches only what it was given, in the direction it was given. The
//!   machine blocks any other access before it reaches memory. That is no
//!   undefined behavior, but the run stops there: the kernel let a device use
//!   an address that it did not give it. What is not blocked is checked as any
//!   access to the memory it is translated to.
//!
//! The two checks rest on different rules. What an access to the memory breaks
//! are the rules of Rust, and it is reported as undefined behavior. Handing
//! memory over is a rule between the kernel and its devices: breaking it is an
//! error of the kernel, but Rust does not define it, so it is reported as
//! `machine rule violation (dma)`.
//!
//! Memory that is handed over stays so until it is taken back, whoever owns it
//! then. So giving it back to an allocator before that is reported the same
//! way, when it happens (`check_freed`): pages, memory of a pool, and a kernel
//! object. Once it had a new owner, nothing would tell a device's access to it
//! from a good one.
//!
//! # Data races
//!
//! The devices are a party to data races, apart from every thread (all devices are one party). What
//! they read and write in an interpreter allocation is an access of theirs,
//! and an access of a thread to the same bytes that is not ordered with it is
//! a data race. These order the two:
//!
//! - handing memory over, and a store to a register of a device that does
//!   DMA: what the thread did before happens before what the devices do from
//!   then on;
//! - taking memory back, a load from a register of such a device, and an
//!   interrupt of a device that the CPU takes: what the devices did before
//!   happens before what the thread does from then on. A timer or an IPI says
//!   nothing about the devices;
//! - a volatile or an atomic access to memory that is handed over: both, the
//!   second after the access. Memory that a device may change is accessed
//!   this way, so such an access never races with the devices; an access of
//!   another kind does unless one of the above came between.
//!
//! This orders more than hardware does (a device works on after it sent an
//! interrupt, and one device is not another), which can hide a data race but
//! never reports one that is not there. Untyped pages are not checked for
//! data races, so rings and buffers there are not affected.

use rustc_abi::{Align, Size};
use rustc_middle::mir::interpret::{AllocInit, alloc_range};
use rustc_middle::ty;

use super::config::{boot_pt_linear_mapping_base_vaddr, total_mem_size};
use super::physical_mem::kernel_copy;
use crate::*;

/// The DMA access under way (`MiriMachine::dma`). It stays there when the
/// access fails, for the error report (`MiriMachine::device_acting_notes`).
pub struct DmaAccess {
    write: bool,
    /// Without address translation: the first byte of the access that the
    /// kernel has not handed to devices.
    not_handed_over: Option<u64>,
}

impl DmaAccess {
    fn direction(&self) -> &'static str {
        if self.write { "write" } else { "read" }
    }

    /// For an error of the access to the memory itself.
    pub fn not_handed_over_note(&self) -> Option<String> {
        let byte = self.not_handed_over?;
        Some(format!(
            "the kernel has not handed the byte at physical address {byte:#x} to devices to {} (`kern_miri_dma_map`)",
            self.direction()
        ))
    }
}

/// Writes `bytes` at device address `daddr`, as a device does.
pub fn device_write<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    daddr: u64,
    bytes: &[u8],
) -> InterpResult<'tcx> {
    let pieces = begin(this, daddr, bytes.len(), true)?;
    write_pieces(this, pieces, bytes)?;
    check_handed_over(this, daddr, bytes.len())?;
    end(this);
    interp_ok(())
}

/// Begins a DMA access: finds the memory it reaches, in `pieces`.
fn begin<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    daddr: u64,
    len: usize,
    write: bool,
) -> InterpResult<'tcx, Vec<(u64, usize)>> {
    let mappings = &this.machine.dma_mappings;
    let (memory, not_handed_over) = if mappings.translation {
        match mappings.translate(daddr, len as u64, write) {
            Ok(memory) => (memory, None),
            Err(byte) => {
                this.machine.dma = Some(DmaAccess { write, not_handed_over: None });
                let what = if write { "write" } else { "read" };
                throw_machine_rule!(
                    Dma,
                    "a device tried to {what} {len} bytes at device address {daddr:#x}, but the kernel has not handed the byte at {byte:#x} to devices to {what} (`kern_miri_dma_map`)"
                );
            }
        }
    } else {
        (vec![(daddr, len as u64)], mappings.first_not_handed_over(daddr, len as u64, write))
    };
    if not_handed_over.is_some() {
        // A device reaches the memory all the same, so it is looked at as if the
        // kernel had exposed its address: an error of the access is then about the
        // memory. The run ends with this access, so no later one finds it exposed.
        let end = daddr.saturating_add(len as u64);
        for alloc_id in allocations_in(this, daddr, end).collect::<Vec<_>>() {
            crate::alloc_addresses::expose_tag(daddr as usize, alloc_id, this);
        }
    }
    this.machine.dma = Some(DmaAccess { write, not_handed_over });
    this.set_devices_act(true);
    let mut all = Vec::new();
    for (paddr, len) in memory {
        all.extend(pieces(this, paddr, len as usize)?);
    }
    interp_ok(all)
}

/// The memory took the DMA access; without address translation, reports it if
/// the kernel had not handed all of that memory to devices.
fn check_handed_over<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    daddr: u64,
    len: usize,
) -> InterpResult<'tcx> {
    let access = this.machine.dma.as_mut().unwrap();
    // The error says it, so its report needs no note about it.
    if let Some(byte) = access.not_handed_over.take() {
        let did = if access.write { "wrote" } else { "read" };
        throw_machine_rule!(
            Dma,
            "a device {did} {len} bytes at physical address {daddr:#x}, but the kernel has not handed the byte at {byte:#x} to devices to {} (`kern_miri_dma_map`)",
            access.direction()
        );
    }
    interp_ok(())
}

/// Ends a DMA access that did not fail.
fn end(this: &mut MiriInterpCx<'_>) {
    this.machine.dma = None;
    this.set_devices_act(false);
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

/// Reads `len` bytes at device address `daddr`, as a device does.
///
/// Uninitialized bytes are not supported: the device would see arbitrary
/// values, which KMiri cannot give it.
pub fn device_read<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    daddr: u64,
    len: usize,
) -> InterpResult<'tcx, Vec<u8>> {
    let pieces = begin(this, daddr, len, false)?;
    let (bytes, uninit) = read_pieces(this, pieces, len)?;
    check_handed_over(this, daddr, len)?;
    if let Some((start, len)) = uninit {
        throw_unsup_format!(
            "a device read uninitialized memory in {len} bytes at physical address {start:#x}"
        );
    }
    end(this);
    interp_ok(bytes)
}

/// Reads the `pieces`, `len` bytes in all, and returns them and the first
/// piece that is not all initialized.
fn read_pieces<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    pieces: Vec<(u64, usize)>,
    len: usize,
) -> InterpResult<'tcx, (Vec<u8>, Option<(u64, usize)>)> {
    let kind = MiriMemoryKind::Machine.into();
    let mut out = Vec::with_capacity(len);
    let mut uninit = None;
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
            uninit.get_or_insert((start, len));
        }
        out.extend(bytes);
    }
    interp_ok((out, uninit))
}

/// The kernel's linear mapping of `paddr` (`paddr` itself on a machine without
/// page tables), as an address with no provenance:
/// the access finds whatever is there, as an access through a pointer cast
/// from that address does.
fn device_ptr(paddr: u64) -> Pointer {
    let vaddr = boot_pt_linear_mapping_base_vaddr() as u64 + paddr;
    Pointer::new(Some(Provenance::Wildcard), Size::from_bytes(vaddr))
}

/// Memory handed to devices that is contiguous for them and in RAM: the `len`
/// bytes at device address `daddr` are those at physical address `paddr`.
#[derive(Clone, Copy)]
struct Segment {
    daddr: u64,
    paddr: u64,
    len: u64,
}

/// What one `kern_miri_dma_map` handed to devices.
struct DmaMapping {
    daddr: u64,
    len: u64,
    /// The physical memory it was then, in the order of the device addresses.
    segments: Vec<Segment>,
    /// Whether a device may read it.
    read: bool,
    /// Whether a device may write it.
    write: bool,
}

/// What the kernel handed to devices (`kern_miri_dma_map`).
pub struct DmaMappings {
    /// Whether the accesses of the devices go through address translation.
    pub translation: bool,
    /// The mappings not taken back yet, in the order they were made.
    live: Vec<DmaMapping>,
}

impl DmaMappings {
    pub fn new(translation: bool) -> Self {
        DmaMappings { translation, live: Vec::new() }
    }

    /// The memory that devices may write if `write`, and read otherwise.
    fn segments(&self, write: bool) -> impl Iterator<Item = Segment> {
        self.live
            .iter()
            .filter(move |mapping| if write { mapping.write } else { mapping.read })
            .flat_map(|mapping| mapping.segments.iter().copied())
    }

    /// With address translation: the physical memory, as `(start, len)`, that
    /// the `len` bytes at device address `daddr` are, or the first byte that
    /// has none.
    fn translate(&self, daddr: u64, len: u64, write: bool) -> Result<Vec<(u64, u64)>, u64> {
        let mut memory = Vec::new();
        let (mut at, mut left) = (daddr, len);
        while left > 0 {
            let segment = self
                .segments(write)
                .find(|segment| at.checked_sub(segment.daddr).is_some_and(|n| n < segment.len))
                .ok_or(at)?;
            let offset = at - segment.daddr;
            let run = left.min(segment.len - offset);
            memory.push((segment.paddr + offset, run));
            at = at.wrapping_add(run);
            left -= run;
        }
        Ok(memory)
    }

    /// Without address translation: the first of the `len` bytes at physical
    /// address `paddr` that is not handed to devices, to write if `write` and
    /// to read otherwise.
    fn first_not_handed_over(&self, paddr: u64, len: u64, write: bool) -> Option<u64> {
        let end = paddr.saturating_add(len);
        let mut ranges: Vec<(u64, u64)> = self
            .segments(write)
            .map(|segment| (segment.paddr, segment.paddr + segment.len))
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
        (covered < end).then_some(covered)
    }
}

/// The addresses `vaddr..end` of the kernel, split at the page bounds: the
/// start, the physical address (`None` if none is mapped there) and the length
/// of each piece.
fn frames_of(vaddr: u64, end: u64) -> impl Iterator<Item = (u64, Option<u64>, u64)> {
    let page = super::page_size() as u64;
    let mut at = vaddr;
    std::iter::from_fn(move || {
        if at >= end {
            return None;
        }
        let start = at;
        at = (start - start % page).saturating_add(page).min(end);
        let v = start as usize;
        let linear = || {
            super::try_kernel_code_vaddr_to_paddr(v)
                .or_else(|| super::try_boot_pt_vaddr_to_paddr(v))
        };
        // Not through the TLB: the CPU accesses nothing here.
        let paddr = match super::physical_mem().page_table() {
            Some(table) => table.page_walk(v).or_else(linear),
            None => Some(linear().unwrap_or(v)),
        };
        Some((start, paddr.map(|paddr| paddr as u64), at - start))
    })
}

/// What the kernel gives back to an allocator, for `check_freed`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Freed {
    Pages,
    Pool,
    Object,
}

/// The kernel gives the `len` bytes at physical address `paddr` back to an
/// allocator. If they are still handed to devices, that is reported: a device
/// may go on using them when they belong to someone else.
///
/// An object may lie in memory that is handed over for longer than the object
/// lives (a pool of buffers that the kernel maps once), so for an object only
/// a mapping that lies within it counts.
pub fn check_freed<'tcx>(
    this: &MiriInterpCx<'tcx>,
    paddr: u64,
    len: u64,
    freed: Freed,
) -> InterpResult<'tcx> {
    let end = paddr.saturating_add(len);
    let inside = |segment: &Segment| paddr <= segment.paddr && segment.paddr + segment.len <= end;
    let found = this
        .machine
        .dma_mappings
        .live
        .iter()
        .filter(|mapping| freed != Freed::Object || mapping.segments.iter().all(inside))
        .flat_map(|mapping| &mapping.segments)
        .find(|segment| segment.paddr < end && paddr < segment.paddr + segment.len);
    if let Some(segment) = found {
        let what = match freed {
            Freed::Pages => "pages",
            Freed::Pool => "memory of a pool",
            Freed::Object => "an object",
        };
        throw_machine_rule!(
            Dma,
            "the kernel frees {what}, {len} bytes at physical address {paddr:#x}, but the byte at {:#x} is still handed to devices: it was not taken back (`kern_miri_dma_unmap`)",
            segment.paddr.max(paddr)
        );
    }
    interp_ok(())
}

/// `check_freed` for the `len` bytes at address `vaddr` of the kernel.
pub fn check_freed_at<'tcx>(
    this: &MiriInterpCx<'tcx>,
    vaddr: u64,
    len: u64,
    freed: Freed,
) -> InterpResult<'tcx> {
    if this.machine.dma_mappings.live.is_empty() {
        return interp_ok(());
    }
    let mut runs: Vec<(u64, u64)> = Vec::new();
    for (_, paddr, len) in frames_of(vaddr, vaddr.saturating_add(len)) {
        let Some(paddr) = paddr else { continue };
        match runs.last_mut() {
            Some((start, run)) if *start + *run == paddr => *run += len,
            _ => runs.push((paddr, len)),
        }
    }
    for (paddr, len) in runs {
        check_freed(this, paddr, len, freed)?;
    }
    interp_ok(())
}

/// `kern_miri_dma_map(daddr, ptr, len, direction)`: the kernel hands the `len`
/// bytes at `ptr` to devices, which reach them at device address `daddr`, to
/// read (`direction` 0), to write (1) or both (2).
pub fn dma_map<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    daddr: u64,
    ptr: Pointer,
    len: u64,
    direction: u64,
) -> InterpResult<'tcx> {
    let (read, write) = match direction {
        0 => (true, false),
        1 => (false, true),
        2 => (true, true),
        _ =>
            throw_machine_stop!(TerminationInfo::Abort(format!(
                "`kern_miri_dma_map`: direction {direction} is not 0 (the device reads), 1 (the device writes) or 2 (both)"
            ))),
    };
    if len == 0 {
        return interp_ok(());
    }
    let vaddr = ptr.addr().bytes();
    let Some(end) = vaddr.checked_add(len) else {
        throw_machine_rule!(Dma, "`kern_miri_dma_map`: {len} bytes at {vaddr:#x} wrap around");
    };
    if daddr.checked_add(len).is_none() {
        throw_machine_stop!(TerminationInfo::Abort(format!(
            "`kern_miri_dma_map`: {len} bytes at device address {daddr:#x} wrap around"
        )));
    }
    let mut segments: Vec<Segment> = Vec::new();
    for (at, paddr, len) in frames_of(vaddr, end) {
        let Some(paddr) = paddr else {
            throw_machine_rule!(
                Dma,
                "`kern_miri_dma_map`: no physical memory is mapped at {at:#x}"
            );
        };
        match segments.last_mut() {
            Some(last) if last.paddr + last.len == paddr => last.len += len,
            _ => segments.push(Segment { daddr: daddr + (at - vaddr), paddr, len }),
        }
    }
    let mappings = &this.machine.dma_mappings;
    if mappings.translation {
        // Two segments give some device address different memory if they
        // overlap and translate by different offsets.
        let other = |new: &Segment| {
            mappings.live.iter().flat_map(|mapping| &mapping.segments).any(|old| {
                new.daddr < old.daddr + old.len
                    && old.daddr < new.daddr + new.len
                    && new.paddr.wrapping_sub(new.daddr) != old.paddr.wrapping_sub(old.daddr)
            })
        };
        if let Some(segment) = segments.iter().find(|segment| other(segment)) {
            throw_machine_stop!(TerminationInfo::Abort(format!(
                "`kern_miri_dma_map`: some of the {} bytes at device address {:#x} are other memory that is still handed to devices",
                segment.len, segment.daddr
            )));
        }
    } else if segments[0].paddr != daddr {
        throw_machine_stop!(TerminationInfo::Abort(format!(
            "`kern_miri_dma_map`: the device address {daddr:#x} is not the physical address of the memory, {:#x}: this machine has no address translation for devices (`dma_translation`)",
            segments[0].paddr
        )));
    }
    if let Some(provenance) = ptr.provenance {
        this.expose_provenance(provenance)?;
    }
    this.machine.dma_mappings.live.push(DmaMapping { daddr, len, segments, read, write });
    this.thread_to_devices(true);
    interp_ok(())
}

/// `kern_miri_dma_unmap(daddr, len)`: the kernel takes back what one
/// `kern_miri_dma_map(daddr, _, len, _)` handed to devices, the last one if
/// there are several.
pub fn dma_unmap<'tcx>(this: &mut MiriInterpCx<'tcx>, daddr: u64, len: u64) -> InterpResult<'tcx> {
    if len == 0 {
        return interp_ok(());
    }
    let live = &mut this.machine.dma_mappings.live;
    let Some(index) = live.iter().rposition(|m| m.daddr == daddr && m.len == len) else {
        throw_machine_rule!(
            Dma,
            "`kern_miri_dma_unmap`: the {len} bytes at device address {daddr:#x} are not handed to devices (`kern_miri_dma_map`)"
        );
    };
    live.remove(index);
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
    live.iter()
        .flat_map(|mapping| &mapping.segments)
        .any(|segment| segment.paddr < end && start < segment.paddr + segment.len)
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

/// The allocations of the interpreter that hold a byte of physical memory in
/// `[paddr, end)`.
fn allocations_in(this: &MiriInterpCx<'_>, paddr: u64, end: u64) -> impl Iterator<Item = AllocId> {
    let candidates: Vec<(u64, AllocId)> = {
        let state = this.machine.alloc_addresses.borrow();
        let map = &state.int_to_ptr_map;
        let first = map.partition_point(|(base, _)| *base < paddr);
        let last = map.partition_point(|(base, _)| *base < end);
        map.range_to_vec(first.saturating_sub(1)..last)
    };
    candidates
        .into_iter()
        .filter(move |&(base, alloc_id)| {
            base + this.get_alloc_info(alloc_id).size.bytes() > paddr
        })
        .map(|(_, alloc_id)| alloc_id)
}

/// Whether an allocation of the interpreter holds a byte of physical memory in
/// `[paddr, end)`.
pub fn overlaps_allocation(this: &MiriInterpCx<'_>, paddr: u64, end: u64) -> bool {
    allocations_in(this, paddr, end).next().is_some()
}

/// Splits the `len` bytes at `paddr` at the bounds of the interpreter
/// allocations there: each piece is one allocation or lies outside all of
/// them.
fn pieces<'tcx>(
    this: &MiriInterpCx<'tcx>,
    paddr: u64,
    len: usize,
) -> InterpResult<'tcx, Vec<(u64, usize)>> {
    let Some(end) = paddr.checked_add(len as u64).filter(|&end| {
        end <= total_mem_size() as u64 && super::is_ram_range(paddr as usize, len)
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
    let mut cuts = vec![paddr, end];
    for (base, alloc_id) in candidates {
        let size = this.get_alloc_info(alloc_id).size.bytes();
        if size == 0 || base + size <= paddr {
            continue;
        }
        cuts.extend([base, base + size].into_iter().filter(|&cut| paddr < cut && cut < end));
    }
    cuts.sort_unstable();
    cuts.dedup();
    interp_ok(cuts.windows(2).map(|w| (w[0], (w[1] - w[0]) as usize)).collect())
}
