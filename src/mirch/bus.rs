//! The device bus: the register windows of the devices that the KMiri config
//! names, in one table of physical address ranges.
//!
//! A kernel reaches a device register with a volatile load or store
//! (`volatile_on_device`), which goes through this table. Its address is
//! translated by the current page table if there is one; without one (a
//! kernel without an MMU) it is the physical address.
//!
//! An access that overlaps a device's window goes to that device, which
//! reports one that is not exactly one of its registers. An access outside
//! every window is not a device access: the caller handles it as memory, and
//! reports it outside RAM, where the machine has nothing.
//!
//! Every device is virtio on the MMIO transport (`virtio_mmio.rs`), or such a
//! transport without a device (`virtio_mmio_empty.rs`). A kernel finds them
//! in the boot information (`boot_info.rs`), in the order of their addresses.
//!
//! A device is taken out of the machine while it acts, so that it can use the
//! interpreter: access memory (DMA, `dma.rs`), read the time, wake a CPU.

use rustc_abi::Size;
use rustc_middle::mir::interpret::alloc_range;
use rustc_middle::ty::layout::TyAndLayout;
use rustc_middle::ty::{self, Ty};
use rustc_target::spec::Arch;

use super::{
    KMiriConfigToml, VirtioBlk, VirtioConsole, VirtioGpu, VirtioKeyboard, VirtioMmio,
    VirtioMmioEmpty, VirtioNet, VirtioRng, physical_mem,
};
use crate::*;

/// One load or store of `size` bytes at physical address `paddr`.
pub struct DeviceAccess<'tcx> {
    pub paddr: u64,
    pub size: u64,
    /// The type of a volatile access; `None` for an integer: a piece of an
    /// access of another type that `volatile_on_device` splits.
    pub ty: Option<Ty<'tcx>>,
}

impl DeviceAccess<'_> {
    /// One past the last byte accessed.
    pub fn end(&self) -> u64 {
        self.paddr.saturating_add(self.size)
    }
}

/// A device on the bus.
pub trait Device {
    /// The register window: `size` bytes at physical address `base`.
    fn window(&self) -> (u64, u64);

    /// Performs `access`, which overlaps the window: a load if `value` is
    /// `None`, returning the value read, or a store of `value`. A store of a
    /// type that is not an integer passes 0 as `value`.
    fn access<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        access: &DeviceAccess<'tcx>,
        value: Option<u64>,
    ) -> InterpResult<'tcx, u64>;

    /// The number of the device's interrupt line (`irq.rs`).
    fn irq_line(&self) -> u32;

    /// Whether the device wants an interrupt: its line is active.
    fn irq_active(&self) -> bool;

    /// The time (`clock.rs`) at which the device next changes by itself,
    /// without an access (input that arrives at a set time, a request it
    /// completes), if it will.
    fn next_event(&self) -> Option<u64> {
        None
    }

    /// Whether the device accesses RAM (DMA, `dma.rs`). A store to a register
    /// of such a device and a load from one synchronize the CPU with the
    /// devices.
    fn does_dma(&self) -> bool {
        false
    }

    /// Brings the device up to time `now` (`clock.rs`): what was due by then
    /// has happened. What the device does then (DMA) it does on the CPU
    /// thread that is active when the time comes.
    fn advance<'tcx>(&mut self, _this: &mut MiriInterpCx<'tcx>, _now: u64) -> InterpResult<'tcx> {
        interp_ok(())
    }
}

/// Brings the devices up to the current time (`advance_devices`) if one of
/// them was to change by itself by now.
pub fn advance_due_devices<'tcx>(this: &mut MiriInterpCx<'tcx>) -> InterpResult<'tcx> {
    if this.machine.next_device_event != u64::MAX
        && this.machine.time_now() >= this.machine.next_device_event
    {
        advance_devices(this)?;
    }
    interp_ok(())
}

/// Brings every device up to the current time, and records when the next one
/// changes by itself (`MiriMachine::next_device_event`).
pub fn advance_devices<'tcx>(this: &mut MiriInterpCx<'tcx>) -> InterpResult<'tcx> {
    let now = this.machine.time_now();
    let mut next = u64::MAX;
    for index in 0..this.machine.devices.len() {
        let Some(mut device) = this.machine.devices[index].take() else { continue };
        this.machine.device_acting = Some((device.window().0, true));
        let result = device.advance(this, now);
        next = next.min(device.next_event().unwrap_or(u64::MAX));
        this.machine.devices[index] = Some(device);
        result?;
        this.machine.device_acting = None;
    }
    this.machine.next_device_event = next;
    this.machine.update_irq_lines();
    interp_ok(())
}

/// The devices of the KMiri config, by the address of their registers.
pub fn devices_from_config(toml: &KMiriConfigToml) -> Vec<Option<Box<dyn Device>>> {
    let mmio = |base_addr, irq, delay, device| -> Box<dyn Device> {
        Box::new(VirtioMmio::new(base_addr, irq, delay, device, toml.dma_translation()))
    };
    let mut devices: Vec<Box<dyn Device>> = Vec::new();
    for blk in toml.virtio_blk() {
        let device = Box::new(VirtioBlk::new(blk));
        devices.push(mmio(blk.base_addr, blk.irq, blk.delay, device));
    }
    for rng in toml.virtio_rng() {
        devices.push(mmio(rng.base_addr, rng.irq, rng.delay, Box::new(VirtioRng)));
    }
    for console in toml.virtio_console() {
        let device = Box::new(VirtioConsole::new(&console.input));
        devices.push(mmio(console.base_addr, console.irq, console.delay, device));
    }
    for net in toml.virtio_net() {
        let device = Box::new(VirtioNet::new(&net.mac, net.peer));
        devices.push(mmio(net.base_addr, net.irq, net.delay, device));
    }
    for gpu in toml.virtio_gpu() {
        let device = Box::new(VirtioGpu::new(gpu));
        devices.push(mmio(gpu.base_addr, gpu.irq, gpu.delay, device));
    }
    for keyboard in toml.virtio_keyboard() {
        let device = Box::new(VirtioKeyboard::new(&keyboard.input));
        devices.push(mmio(keyboard.base_addr, keyboard.irq, keyboard.delay, device));
    }
    for transport in toml.virtio_mmio_empty() {
        devices.push(Box::new(VirtioMmioEmpty::new(transport)));
    }
    devices.sort_by_key(|device| device.window().0);
    devices.into_iter().map(Some).collect()
}

/// The index of the device whose window `access` overlaps.
fn device_of(machine: &MiriMachine<'_>, access: &DeviceAccess<'_>) -> Option<usize> {
    machine.devices.iter().position(|device| {
        device.as_ref().is_some_and(|device| {
            let (base, size) = device.window();
            access.end() > base && access.paddr < base + size
        })
    })
}

/// Whether the `size` bytes at physical address `paddr` overlap the register
/// window of a device.
pub fn overlaps_device(machine: &MiriMachine<'_>, paddr: u64, size: u64) -> bool {
    device_of(machine, &DeviceAccess { paddr, size, ty: None }).is_some()
}

/// The register window (base, size) of the device whose window holds physical
/// address `paddr`.
pub fn device_window_at(machine: &MiriMachine<'_>, paddr: u64) -> Option<(u64, u64)> {
    machine
        .devices
        .iter()
        .flatten()
        .map(|device| device.window())
        .find(|&(base, size)| (base..base + size).contains(&paddr))
}

/// Performs `access` (a load if `value` is `None`, else a store of `value`) on
/// the device whose window it overlaps, and returns the value read (0 for a
/// store); `None` if it overlaps no window.
pub fn device_access<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    access: &DeviceAccess<'tcx>,
    value: Option<u64>,
) -> InterpResult<'tcx, Option<u64>> {
    let Some(index) = device_of(&this.machine, access) else { return interp_ok(None) };
    on_device(this, index, value.is_some(), |device, this| device.access(this, access, value))
        .map(Some)
}

/// Lets device `index` act: takes it out of the machine, brings it up to the
/// current time, runs `access` on it, and then brings every device up to date
/// (`advance_devices`), which sends the interrupts the access caused.
///
/// `store` tells whether the access is a store. To a device that does DMA,
/// what the CPU did before a store happens before what the devices do from
/// then on, and what the devices did before a load happens before what the
/// CPU does after it (`dma.rs`).
fn on_device<'tcx, T>(
    this: &mut MiriInterpCx<'tcx>,
    index: usize,
    store: bool,
    access: impl FnOnce(&mut dyn Device, &mut MiriInterpCx<'tcx>) -> InterpResult<'tcx, T>,
) -> InterpResult<'tcx, T> {
    let mut device = this.machine.devices[index].take().unwrap();
    let does_dma = device.does_dma();
    if does_dma && store {
        this.thread_to_devices(false);
    }
    let now = this.machine.time_now();
    this.machine.device_acting = Some((device.window().0, true));
    let result = device.advance(this, now).and_then(|()| {
        this.machine.device_acting = Some((device.window().0, false));
        access(&mut *device, this)
    });
    this.machine.devices[index] = Some(device);
    let result = result?;
    this.machine.device_acting = None;
    advance_devices(this)?;
    if does_dma && !store {
        this.devices_to_thread();
    }
    interp_ok(result)
}

/// The physical address that a volatile access at `addr` goes to: through the
/// current page table if there is one, else `addr` itself.
fn device_paddr(addr: u64) -> Option<u64> {
    match physical_mem().page_table() {
        Some(page_table) => super::cpu_page_walk(page_table, addr as usize).map(|paddr| paddr as u64),
        None => Some(addr),
    }
}

/// Performs the volatile intrinsic `instance` if it is a store to the transmit register of the
/// console (`boot_info.rs`), and returns whether it was.
fn volatile_on_console<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    instance: ty::Instance<'tcx>,
    args: &[OpTy<'tcx>],
) -> InterpResult<'tcx, bool> {
    let Some((register, addr)) = this.machine.console else { return interp_ok(false) };
    let [ptr, value] = args else { return interp_ok(false) };
    if this.tcx.item_name(instance.def_id()).as_str() != "volatile_store" {
        return interp_ok(false);
    }
    let ptr = this.read_pointer(ptr)?;
    if ptr.addr().bytes() != addr
        || matches!(ptr.provenance, Some(Provenance::Concrete { alloc_id, .. }) if alloc_id != register)
    {
        return interp_ok(false);
    }
    if value.layout.size.bytes() != 1 || !value.layout.ty.is_integral() {
        throw_unsup_format!(
            "a store of `{}` to the transmit register of the console, which takes one byte",
            value.layout.ty
        );
    }
    let byte = [this.read_scalar(value)?.to_u8()?];
    if this.machine.debugger.is_some() {
        this.machine.push_debugger_output(false, &byte);
    } else {
        use std::io::Write;
        // Also what is not a whole line yet: an error may be next, on standard error.
        let mut stdout = std::io::stdout();
        let _ignore = stdout.write_all(&byte).and_then(|()| stdout.flush());
    }
    if super::console_shows(&byte) {
        // Devices waiting for a text look at it before the next basic block.
        this.machine.next_device_event = 0;
    }
    interp_ok(true)
}

/// Performs the volatile intrinsic `instance` if its pointer lands in the
/// register window of a device, and returns whether it did.
pub fn volatile_on_device<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    instance: ty::Instance<'tcx>,
    args: &[OpTy<'tcx>],
    dest: &PlaceTy<'tcx>,
) -> InterpResult<'tcx, bool> {
    if volatile_on_console(this, instance, args)? {
        return interp_ok(true);
    }
    if this.machine.devices.is_empty() {
        return interp_ok(false);
    }
    let name = this.tcx.item_name(instance.def_id());
    let (ptr, layout, value) = match name.as_str() {
        "volatile_load" | "unaligned_volatile_load" => {
            let [ptr] = args else { return interp_ok(false) };
            (this.read_pointer(ptr)?, dest.layout, None)
        }
        "volatile_store" | "unaligned_volatile_store" => {
            let [ptr, val] = args else { return interp_ok(false) };
            (this.read_pointer(ptr)?, val.layout, Some(val))
        }
        _ => return interp_ok(false),
    };
    let Some(paddr) = device_paddr(ptr.addr().bytes()) else { return interp_ok(false) };
    // A register type that wraps an integer (`struct Volatile<u32>(u32)`) is
    // that integer to the device: the bus moves the same bytes.
    let integral = layout.ty.is_integral()
        || matches!(layout.backend_repr, rustc_abi::BackendRepr::Scalar(scalar)
            if matches!(scalar.primitive(), rustc_abi::Primitive::Int(..))
                && scalar.is_always_valid(this));
    let access = DeviceAccess { paddr, size: layout.size.bytes(), ty: (!integral).then_some(layout.ty) };
    if device_of(&this.machine, &access).is_none() {
        return interp_ok(false);
    }
    if !integral && this.tcx.sess.target.arch == Arch::X86_64 && access.size <= 8 {
        split_on_device(this, paddr, layout, value, dest)?;
        return interp_ok(true);
    }
    let value = match value {
        None => None,
        // Devices take at most 8 bytes.
        Some(val) if integral => Some(this.read_scalar(val)?.to_uint(layout.size)? as u64),
        // The device reports the type before it uses the value.
        Some(_) => Some(0),
    };
    let read = device_access(this, &access, value)?.unwrap();
    if value.is_none() {
        assert!(integral, "a device returned a value for a load of type `{}`", layout.ty);
        this.write_scalar(Scalar::from_uint(read, layout.size), dest)?;
    }
    interp_ok(true)
}

/// A volatile access to a device of a type that is not an integer and has at
/// most 8 bytes, on x86-64: virtio-net's MAC address as `ReadOnly<[u8; 6]>`,
/// a struct, a float. rustc moves it as an integer of its size, and the backend
/// as the accesses that make that integer up, each of the largest power of two
/// bytes that is left: `[u8; 6]` is 4 bytes at its address and 2 after them,
/// `[u8; 7]` is 4, 2 and 1. The device gets those accesses, at increasing
/// addresses. LLVM may issue them in another order (it does for 7 bytes), which
/// only a register that acts when it is read or written could tell.
fn split_on_device<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    paddr: u64,
    layout: TyAndLayout<'tcx>,
    value: Option<&OpTy<'tcx>>,
    dest: &PlaceTy<'tcx>,
) -> InterpResult<'tcx> {
    let size = layout.size.bytes();
    let kind = MiriMemoryKind::Machine.into();
    let tmp = this.allocate(layout, kind)?;
    let mut bytes = vec![0u8; size as usize];
    if let Some(val) = value {
        this.copy_op(val, &tmp)?;
        let (alloc_id, _, _) = this.ptr_get_alloc_id(tmp.ptr(), 0)?;
        let alloc = this.get_alloc_raw(alloc_id)?;
        let range = alloc_range(Size::ZERO, layout.size);
        if alloc.init_mask().is_range_initialized(range).is_err() {
            throw_unsup_format!(
                "a volatile store of `{}` at {paddr:#x} with uninitialized bytes (padding): the device would see arbitrary values, which KMiri cannot give it",
                layout.ty
            );
        }
        bytes.copy_from_slice(alloc.get_bytes_unchecked(range));
    }
    let mut offset = 0;
    while offset < size {
        let piece = 1u64 << (size - offset).ilog2();
        let range = offset as usize..(offset + piece) as usize;
        let value = value.map(|_| {
            let mut word = [0u8; 8];
            word[..range.len()].copy_from_slice(&bytes[range.clone()]);
            u64::from_le_bytes(word)
        });
        let access = DeviceAccess { paddr: paddr + offset, size: piece, ty: None };
        let Some(read) = device_access(this, &access, value)? else {
            throw_unsup_format!(
                "a volatile access of `{}` at {paddr:#x}: its {piece} bytes at {:#x} are on no device",
                layout.ty,
                paddr + offset
            );
        };
        if value.is_none() {
            bytes[range].copy_from_slice(&read.to_le_bytes()[..piece as usize]);
        }
        offset += piece;
    }
    if value.is_none() {
        this.write_bytes_ptr(tmp.ptr(), bytes)?;
        this.copy_op(&tmp, dest)?;
    }
    this.deallocate_ptr(tmp.ptr(), None, kind)?;
    interp_ok(())
}
