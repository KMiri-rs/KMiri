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
//! A port access (`kern_miri_port_read` / `kern_miri_port_write`) goes to the
//! device that decodes its port (`Device::port_ranges`), the first port of an
//! access of more than one byte, as QEMU hands an I/O access whole to the
//! region at its address; a port that none decodes floats, as on a PC where
//! nothing answers.
//!
//! An access that overlaps a device's window goes to that device, which
//! reports one that is not exactly one of its registers. An access outside
//! every window is not a device access: the caller handles it as memory, or,
//! outside RAM, as an address where the machine has nothing.
//!
//! A device is taken out of the machine while it acts, so that it can use the
//! interpreter: access memory (DMA, `dma.rs`), read the time, wake a CPU.

use rustc_abi::Size;
use rustc_middle::mir::interpret::alloc_range;
use rustc_middle::ty::layout::TyAndLayout;
use rustc_middle::ty::{self, Ty};
use rustc_target::spec::Arch;

use super::{
    AcpiGed, AcpiPm, Hpet, I8042, IsaDebugExit, LocalApics, Mc146818Rtc, Pit, PCI_CLASS_COMMUNICATION_OTHER, PCI_CLASS_INPUT_KEYBOARD, PCI_CLASS_NETWORK_ETHERNET, PCI_CLASS_OTHERS, PCI_CLASS_SCSI, PciFunction, PciHost, PflashCfi01, Uart16550, VirtioBlk, VirtioConsole, VirtioNet,
    VirtioGpu, VirtioKeyboard, VirtioMmio, VirtioMmioEmpty, VirtioPci, VirtioRng, physical_mem,
};
use crate::*;

/// One load or store of `size` bytes at physical address `paddr`.
pub struct DeviceAccess<'tcx> {
    pub paddr: u64,
    pub size: u64,
    /// The type of a volatile access; `None` for an integer: an access of
    /// `kern_miri_mmio_*`, or a piece of one of another type that
    /// `volatile_on_device` splits.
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

    /// Whether the device decodes some of the bytes `paddr..end`. By default,
    /// whether they overlap the window; a device whose registers move
    /// (the BARs of a PCI function, `pci.rs`) says so itself.
    fn claims(&self, paddr: u64, end: u64) -> bool {
        let (base, size) = self.window();
        end > base && paddr < base + size
    }

    /// The register window (base, size) that holds `paddr`, if the device has
    /// one there. By default, the window; a device whose registers move gives
    /// the one they are in now.
    fn window_at(&self, paddr: u64) -> Option<(u64, u64)> {
        let (base, size) = self.window();
        (base..base + size).contains(&paddr).then_some((base, size))
    }

    /// The I/O port ranges the device decodes, as (first port, number of
    /// ports). An access to a port outside all of them finds a floating bus.
    fn port_ranges(&self) -> Vec<(u16, u16)> {
        Vec::new()
    }

    /// Performs a load (if `value` is `None`) or a store of `size` bytes at
    /// `port`, a port in one of `port_ranges`.
    fn port_access<'tcx>(
        &mut self,
        _this: &mut MiriInterpCx<'tcx>,
        port: u16,
        _size: u64,
        _value: Option<u32>,
    ) -> InterpResult<'tcx, u32> {
        throw_unsup_format!("the device decoding port {port:#x} does not model port accesses")
    }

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

    /// The interrupt line of the device, if it is connected, high or not: a
    /// source of the PLIC (`plic.rs`) or a pin of the I/O APIC (`ioapic.rs`).
    fn irq_line(&self) -> Option<u32> {
        None
    }

    /// How many times the device has asserted its line so far: driven it high,
    /// whether or not it already was, as QEMU's `qemu_set_irq(line, 1)` does.
    /// An edge-triggered pin of the I/O APIC delivers one interrupt for each,
    /// and each makes the source of the PLIC pending.
    fn irq_asserts(&self) -> u64 {
        0
    }

    /// The connected interrupt lines of the device, each with how many times
    /// the device has asserted it so far (as `irq_asserts`). By default, the
    /// line of `irq_line`; a device with several lines (the keyboard and mouse
    /// lines of the i8042, `i8042.rs`) gives them all.
    fn irq_lines(&self) -> Vec<(u32, u64)> {
        self.irq_line().map(|line| (line, self.irq_asserts())).into_iter().collect()
    }

    /// The messages the device has sent to the local APICs (MSI, MSI-X) since
    /// the last call: for each, the device's PCI slot, the destination APIC
    /// ID and the vector.
    fn take_msis(&mut self) -> Vec<(u8, u8, u8)> {
        Vec::new()
    }

    /// The time (`clock.rs`) at which the device next changes by itself,
    /// without an access (input that arrives at a set time, a request it
    /// completes), if it will.
    fn next_event(&self) -> Option<u64> {
        None
    }

    /// The timer of the device that is local to CPU `cpu`, if it runs and its
    /// interrupt is not masked: the time (`clock.rs`) at which it next
    /// expires, and the vector it then sends the CPU. The local APICs
    /// (`lapic.rs`) have one.
    fn local_timer(&self, _cpu: usize) -> Option<(u64, u8)> {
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
    route_device_lines(&mut this.machine);
    interp_ok(())
}

/// Sends the messages that devices wrote to the local APICs (MSI, MSI-X) since
/// the last call, then the I/O APIC's messages for the assertions of device
/// lines since the last call, to the CPUs they name.
pub fn route_device_lines(machine: &mut MiriMachine<'_>) {
    let msis: Vec<(u8, u8, u8)> =
        machine.devices.iter_mut().flatten().flat_map(|device| device.take_msis()).collect();
    for (slot, dest, vector) in msis {
        machine.queue_msi(dest, vector, slot);
    }
    if machine.ioapic.is_none() {
        return;
    }
    let lines: Vec<(usize, u32, u64)> = machine
        .devices
        .iter()
        .enumerate()
        .filter_map(|(index, device)| Some((index, device.as_ref()?)))
        .flat_map(|(index, device)| {
            device.irq_lines().into_iter().map(move |(line, asserts)| (index, line, asserts))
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
    if let Some(lapic) = toml.lapic() {
        devices.push(Some(Box::new(LocalApics::new(lapic))));
    }
    if let Some(hpet) = toml.hpet() {
        devices.push(Some(Box::new(Hpet::new(hpet))));
    }
    if let Some(i8042) = toml.i8042() {
        devices.push(Some(Box::new(I8042::new(i8042))));
    }
    if let Some(pit) = toml.pit() {
        devices.push(Some(Box::new(Pit::new(pit))));
    }
    if let Some(exit) = toml.isa_debug_exit() {
        devices.push(Some(Box::new(IsaDebugExit::new(exit))));
    }
    if let Some(rtc) = toml.rtc() {
        let q35 = toml.acpi().is_some_and(|acpi| !acpi.hardware_reduced);
        let rtc = Mc146818Rtc::new(rtc, toml.total_mem_size(), toml.smp().num_cpus(), q35);
        devices.push(Some(Box::new(rtc)));
    }
    if let Some(acpi) = toml.acpi() {
        if acpi.hardware_reduced {
            devices.push(Some(Box::new(AcpiGed)));
        } else {
            devices.push(Some(Box::new(AcpiPm::new())));
        }
    }
    for transport in toml.virtio_mmio_empty() {
        devices.push(Some(Box::new(VirtioMmioEmpty::new(transport))));
    }
    for rng in toml.virtio_rng() {
        devices.push(Some(Box::new(VirtioMmio::new(rng.base_addr, rng.irq, 0, Box::new(VirtioRng)))));
    }
    for console in toml.virtio_console() {
        let device = Box::new(VirtioConsole::new(&console.input, &console.input_after));
        devices.push(Some(Box::new(VirtioMmio::new(console.base_addr, console.irq, 0, device))));
    }
    for net in toml.virtio_net() {
        let device = Box::new(VirtioNet::new(&net.mac, net.peer));
        devices.push(Some(Box::new(VirtioMmio::new(net.base_addr, net.irq, 0, device))));
    }
    for gpu in toml.virtio_gpu() {
        let device = Box::new(VirtioGpu::new(gpu));
        devices.push(Some(Box::new(VirtioMmio::new(gpu.base_addr, gpu.irq, 0, device))));
    }
    for keyboard in toml.virtio_keyboard() {
        let device = Box::new(VirtioKeyboard::new(&keyboard.input));
        devices.push(Some(Box::new(VirtioMmio::new(keyboard.base_addr, keyboard.irq, 0, device))));
    }
    for flash in toml.pflash_cfi01() {
        devices.push(Some(Box::new(PflashCfi01::new(flash))));
    }
    if let Some(pci) = toml.pci() {
        let mut functions: Vec<(u8, Box<dyn PciFunction>)> = Vec::new();
        for rng in toml.virtio_rng_pci() {
            functions.push((rng.slot, Box::new(VirtioPci::new(PCI_CLASS_OTHERS, 0, rng.vectors, Box::new(VirtioRng)))));
        }
        for blk in toml.virtio_blk_pci() {
            let device = Box::new(VirtioBlk::with_disk(blk.capacity_sectors, blk.image.as_deref()));
            functions.push((blk.slot, Box::new(VirtioPci::new(PCI_CLASS_SCSI, blk.delay, blk.vectors, device))));
        }
        for console in toml.virtio_console_pci() {
            let device = Box::new(VirtioConsole::new(&console.input, &console.input_after));
            functions.push((console.slot, Box::new(VirtioPci::new(PCI_CLASS_COMMUNICATION_OTHER, 0, console.vectors, device))));
        }
        for net in toml.virtio_net_pci() {
            let device = Box::new(VirtioNet::new(&net.mac, net.peer));
            functions.push((net.slot, Box::new(VirtioPci::new(PCI_CLASS_NETWORK_ETHERNET, 0, net.vectors, device))));
        }
        for keyboard in toml.virtio_keyboard_pci() {
            let device = Box::new(VirtioKeyboard::new(&keyboard.input));
            functions.push((
                keyboard.slot,
                Box::new(VirtioPci::new(PCI_CLASS_INPUT_KEYBOARD, 0, keyboard.vectors, device)),
            ));
        }
        devices.push(Some(Box::new(PciHost::new(pci, functions))));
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
        .position(|device| {
            device.as_ref().is_some_and(|device| device.claims(access.paddr, access.end()))
        })
        .map(Slot::Device)
}

/// The register window (base, size) of the device whose window holds physical
/// address `paddr`.
pub fn device_window_at(machine: &MiriMachine<'_>, paddr: u64) -> Option<(u64, u64)> {
    let fixed = [
        machine.clint.as_ref().map(|clint| clint.window()),
        machine.plic.as_ref().map(|plic| plic.window()),
        machine.ioapic.as_ref().map(|ioapic| ioapic.window()),
    ];
    fixed
        .into_iter()
        .flatten()
        .find(|&(base, size)| (base..base + size).contains(&paddr))
        .or_else(|| machine.devices.iter().flatten().find_map(|device| device.window_at(paddr)))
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
            return on_device(this, index, value.is_some(), |device, this| {
                device.access(this, access, value)
            })
                .map(Some);
        }
    };
    interp_ok(Some(result?))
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

/// Performs a load (if `value` is `None`) or a store of `size` bytes at
/// `port` on the device that decodes `port`, and returns the value read (0
/// for a store); `None` if no device decodes the port. The device decodes the
/// access by its first port alone, as QEMU hands an I/O access whole to the
/// region at its address (`address_space_translate_internal` does not clamp
/// it, and says why with these ports): q35's 4-byte PCI configuration
/// address at 0xcf8 goes to the PCI host bridge, not to the reset control
/// register at 0xcf9 that it overlaps.
pub fn device_port_access<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    port: u16,
    size: u64,
    value: Option<u32>,
) -> InterpResult<'tcx, Option<u32>> {
    let decodes = |device: &Option<Box<dyn Device>>| {
        device.as_ref().is_some_and(|device| {
            device.port_ranges().iter().any(|&(base, len)| {
                (u32::from(base)..u32::from(base) + u32::from(len)).contains(&u32::from(port))
            })
        })
    };
    let Some(index) = this.machine.devices.iter().position(decodes) else {
        return interp_ok(None);
    };
    on_device(this, index, value.is_some(), |device, this| {
        device.port_access(this, port, size, value)
    })
    .map(Some)
}

/// The physical address that a volatile access at `addr` goes to: through the
/// current page table if there is one, else `addr` itself.
fn device_paddr(addr: u64) -> Option<u64> {
    match physical_mem().page_table() {
        Some(page_table) => super::cpu_page_walk(page_table, addr as usize).map(|paddr| paddr as u64),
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
    // A register type that wraps an integer (`struct Volatile<u32>(u32)`) is
    // that integer to the device: the bus moves the same bytes.
    let integral = layout.ty.is_integral()
        || matches!(layout.backend_repr, rustc_abi::BackendRepr::Scalar(scalar)
            if matches!(scalar.primitive(), rustc_abi::Primitive::Int(..))
                && scalar.is_always_valid(this));
    let access = DeviceAccess { paddr, size: layout.size.bytes(), ty: (!integral).then_some(layout.ty) };
    match slot_of(&this.machine, &access) {
        None => return interp_ok(false),
        // The load reads memory, as any other load there would.
        Some(Slot::Device(index))
            if value.is_none()
                && this.machine.devices[index].as_ref().unwrap().reads_as_memory() =>
            return interp_ok(false),
        Some(_) => {}
    }
    if !integral && this.tcx.sess.target.arch == Arch::X86_64 && access.size <= 8 {
        split_on_device(this, paddr, layout, value, dest)?;
        return interp_ok(true);
    }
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

/// Performs the volatile load or store `instance` if its address maps outside
/// RAM, on x86-64, and returns whether it did. `volatile_on_device` comes
/// first, so no device is there, and nothing else is modelled outside RAM: a
/// load reads 0 and a store is dropped, as on QEMU's PC at an address that is
/// neither RAM nor a device's (`dev/qemu-reference/unassigned`; a port that
/// nothing decodes reads all ones), and drivers take their own "device
/// absent" paths. On other architectures such an access is an access fault;
/// it is left to be reported.
pub fn volatile_outside_ram<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    instance: ty::Instance<'tcx>,
    args: &[OpTy<'tcx>],
    dest: &PlaceTy<'tcx>,
) -> InterpResult<'tcx, bool> {
    if this.tcx.sess.target.arch != Arch::X86_64 {
        return interp_ok(false);
    }
    let name = this.tcx.item_name(instance.def_id());
    let (ptr, load) = match (name.as_str(), args) {
        ("volatile_load" | "unaligned_volatile_load", [ptr]) => (ptr, true),
        ("volatile_store" | "unaligned_volatile_store", [ptr, _]) => (ptr, false),
        _ => return interp_ok(false),
    };
    let ptr = this.read_pointer(ptr)?;
    if super::outside_ram_paddr(ptr.addr().bytes() as usize).is_none() {
        return interp_ok(false);
    }
    if load {
        let dest = this.force_allocation(dest)?;
        let size = dest.layout.size.bytes_usize();
        this.write_bytes_ptr(dest.ptr(), std::iter::repeat_n(0, size))?;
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
