//! The device bus: the register windows of the devices that the KMiri config
//! names, in one table of physical address ranges.
//!
//! A kernel reaches a device register in one of two ways, and both go through
//! this table:
//!
//! - a volatile load or store (`volatile_on_device`). Its address is
//!   translated by the current page table if there is one; without one (a
//!   kernel without an MMU) it is the physical address.
//! - `kern_miri_mmio_read` / `kern_miri_mmio_write` (`foreign_items.rs`), for
//!   kernel virtual addresses that map outside RAM.
//!
//! An access that overlaps a device's window goes to that device, which
//! reports one that is not exactly one of its registers. An access outside
//! every window is not a device access: the caller handles it as memory, or
//! as the floating bus outside RAM.
//!
//! A device is taken out of the machine while it acts, so that it can use the
//! interpreter: access memory (DMA, `dma.rs`), read the time, wake a CPU.

use rustc_middle::ty::{self, Ty};

use super::{
    PflashCfi01, Uart16550, VirtioBlk, VirtioGpu, VirtioMmio, VirtioMmioEmpty, VirtioRng, physical_mem,
};
use crate::*;

/// One load or store of `size` bytes at physical address `paddr`.
pub struct DeviceAccess<'tcx> {
    pub paddr: u64,
    pub size: u64,
    /// The type of a volatile access; `None` for `kern_miri_mmio_*`, which
    /// always move an integer.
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

    /// Whether a load in the window reads the memory there instead of the
    /// device, as a load from a ROM device in ROMD mode does on QEMU: the
    /// array of a flash in read-array mode (`pflash_cfi01.rs`). Stores still
    /// go to the device.
    fn reads_as_memory(&self) -> bool {
        false
    }

    /// The interrupt line of the device, if it is connected and high: a source
    /// of the PLIC (`plic.rs`) or a pin of the I/O APIC (`ioapic.rs`).
    fn raised_irq(&self) -> Option<u32> {
        None
    }

    /// The interrupt line of the device, if it is connected, high or not.
    fn irq_line(&self) -> Option<u32> {
        None
    }

    /// How many times the device has asserted its line so far: driven it high,
    /// whether or not it already was, as QEMU's `qemu_set_irq(line, 1)` does.
    /// An edge-triggered pin of the I/O APIC delivers one interrupt for each.
    fn irq_asserts(&self) -> u64 {
        0
    }

    /// The time (`clock.rs`) at which the device next changes by itself,
    /// without an access (input that arrives at a set time, a request it
    /// completes), if it will.
    fn next_event(&self) -> Option<u64> {
        None
    }

    /// Brings the device up to time `now` (`clock.rs`): what was due by then
    /// has happened. What the device does then (DMA) it does on the CPU
    /// thread that is active when the time comes.
    fn advance<'tcx>(&mut self, _this: &mut MiriInterpCx<'tcx>, _now: u64) -> InterpResult<'tcx> {
        interp_ok(())
    }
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
    route_device_lines(&mut this.machine);
    interp_ok(())
}

/// Sends the I/O APIC's messages for the assertions of device lines since the
/// last call to the CPUs they name.
pub fn route_device_lines(machine: &mut MiriMachine<'_>) {
    if machine.ioapic.is_none() {
        return;
    }
    let lines: Vec<(usize, u32, u64)> = machine
        .devices
        .iter()
        .enumerate()
        .filter_map(|(index, device)| {
            let device = device.as_ref()?;
            Some((index, device.irq_line()?, device.irq_asserts()))
        })
        .collect();
    let messages = machine.ioapic.as_mut().unwrap().take_assertions(&lines);
    for (dest, vector, pin) in messages {
        machine.queue_ioapic_irq(dest, vector, pin);
    }
}

/// The devices of the KMiri config other than the CLINT and the PLIC, which
/// the machine keeps by name for its interrupt logic.
pub fn devices_from_config(toml: &KMiriConfigToml) -> Vec<Option<Box<dyn Device>>> {
    let mut devices: Vec<Option<Box<dyn Device>>> = Vec::new();
    if let Some(blk) = toml.virtio_blk() {
        devices.push(Some(Box::new(VirtioMmio::new(
            blk.mmio_base,
            blk.irq,
            blk.delay,
            Box::new(VirtioBlk::new(blk)),
        ))));
    }
    for uart in toml.uart16550() {
        devices.push(Some(Box::new(Uart16550::new(uart))));
    }
    for transport in toml.virtio_mmio_empty() {
        devices.push(Some(Box::new(VirtioMmioEmpty::new(transport))));
    }
    for rng in toml.virtio_rng() {
        devices.push(Some(Box::new(VirtioMmio::new(rng.base_addr, rng.irq, 0, Box::new(VirtioRng)))));
    }
    for gpu in toml.virtio_gpu() {
        let device = Box::new(VirtioGpu::new(gpu));
        devices.push(Some(Box::new(VirtioMmio::new(gpu.base_addr, gpu.irq, 0, device))));
    }
    for flash in toml.pflash_cfi01() {
        devices.push(Some(Box::new(PflashCfi01::new(flash))));
    }
    devices
}

enum Slot {
    Clint,
    Plic,
    IoApic,
    Device(usize),
}

/// The device whose window `access` overlaps.
fn slot_of(machine: &MiriMachine<'_>, access: &DeviceAccess<'_>) -> Option<Slot> {
    let overlaps = |(base, size): (u64, u64)| access.end() > base && access.paddr < base + size;
    if machine.clint.as_ref().is_some_and(|clint| overlaps(clint.window())) {
        return Some(Slot::Clint);
    }
    if machine.plic.as_ref().is_some_and(|plic| overlaps(plic.window())) {
        return Some(Slot::Plic);
    }
    if machine.ioapic.as_ref().is_some_and(|ioapic| overlaps(ioapic.window())) {
        return Some(Slot::IoApic);
    }
    machine
        .devices
        .iter()
        .position(|device| device.as_ref().is_some_and(|device| overlaps(device.window())))
        .map(Slot::Device)
}

/// Whether the `size` bytes at physical address `paddr` overlap the register
/// window of a device.
pub fn overlaps_device(machine: &MiriMachine<'_>, paddr: u64, size: u64) -> bool {
    slot_of(machine, &DeviceAccess { paddr, size, ty: None }).is_some()
}

/// Performs `access` (a load if `value` is `None`, else a store of `value`) on
/// the device whose window it overlaps, and returns the value read (0 for a
/// store); `None` if it overlaps no window.
pub fn device_access<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    access: &DeviceAccess<'tcx>,
    value: Option<u64>,
) -> InterpResult<'tcx, Option<u64>> {
    let Some(slot) = slot_of(&this.machine, access) else { return interp_ok(None) };
    let result = match slot {
        Slot::Clint => {
            let mut clint = this.machine.clint.take().unwrap();
            let result = clint.access(this, access, value);
            this.machine.clint = Some(clint);
            result
        }
        Slot::Plic => {
            let mut plic = this.machine.plic.take().unwrap();
            let result = plic.access(this, access, value);
            this.machine.plic = Some(plic);
            result
        }
        Slot::IoApic => {
            let mut ioapic = this.machine.ioapic.take().unwrap();
            let result = ioapic.access(this, access, value);
            this.machine.ioapic = Some(ioapic);
            result
        }
        Slot::Device(index) => {
            let mut device = this.machine.devices[index].take().unwrap();
            let now = this.machine.time_now();
            this.machine.device_acting = Some((device.window().0, true));
            let result = device.advance(this, now).and_then(|()| {
                this.machine.device_acting = Some((device.window().0, false));
                device.access(this, access, value)
            });
            this.machine.devices[index] = Some(device);
            let result = result?;
            this.machine.device_acting = None;
            advance_devices(this)?;
            interp_ok(result)
        }
    };
    interp_ok(Some(result?))
}

/// The physical address that a volatile access at `addr` goes to: through the
/// current page table if there is one, else `addr` itself.
fn device_paddr(addr: u64) -> Option<u64> {
    match &physical_mem().page_table {
        Some(page_table) => page_table.page_walk(addr as usize).map(|paddr| paddr as u64),
        None => Some(addr),
    }
}

/// Performs the volatile intrinsic `instance` if its pointer lands in the
/// register window of a device, and returns whether it did.
pub fn volatile_on_device<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    instance: ty::Instance<'tcx>,
    args: &[OpTy<'tcx>],
    dest: &PlaceTy<'tcx>,
) -> InterpResult<'tcx, bool> {
    if this.machine.clint.is_none()
        && this.machine.plic.is_none()
        && this.machine.ioapic.is_none()
        && this.machine.devices.is_empty()
    {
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
    let access = DeviceAccess { paddr, size: layout.size.bytes(), ty: Some(layout.ty) };
    match slot_of(&this.machine, &access) {
        None => return interp_ok(false),
        // The load reads memory, as any other load there would.
        Some(Slot::Device(index))
            if value.is_none()
                && this.machine.devices[index].as_ref().unwrap().reads_as_memory() =>
            return interp_ok(false),
        Some(_) => {}
    }
    let integral = layout.ty.is_integral();
    let value = match value {
        None => None,
        // Devices take at most 8 bytes, except a UART with wide registers,
        // which uses the low byte.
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
