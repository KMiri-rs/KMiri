//! A VirtIO MMIO transport with no device behind it, at the address that a
//! `[[virtio_mmio_empty]]` entry in the KMiri config gives, reached through
//! volatile loads and stores.
//!
//! QEMU's `virt` machines always have their VirtIO MMIO transports, whether or
//! not a device is attached to them; a driver probes each one and finds the
//! device ID 0 ("no device") on the empty ones. This is such a transport, in
//! the non-legacy layout (version 2): `MagicValue` (offset 0x000) reads
//! "virt", `Version` (0x004) reads 2, `DeviceID` (0x008) reads 0 and
//! `VendorID` (0x00c) reads "QEMU". Every other register reads 0, and writes
//! are ignored.

use rustc_middle::ty;
use serde::Deserialize;

use crate::*;

/// `[[virtio_mmio_empty]]` in the KMiri config.
#[derive(Clone, Debug, Deserialize)]
pub struct VirtioMmioEmptyConfigToml {
    /// Physical address of the register window.
    pub base_addr: u64,
}

/// The size of the register window.
pub const VIRTIO_MMIO_EMPTY_WINDOW: u64 = 0x200;

const MAGIC_VALUE: u32 = 0x7472_6976;
const VERSION: u32 = 2;
const VENDOR_QEMU: u32 = 0x554d_4551;

/// The value of the 4-byte register at `offset`.
fn register_value(offset: u64) -> u32 {
    match offset {
        0x000 => MAGIC_VALUE,
        0x004 => VERSION,
        0x00c => VENDOR_QEMU,
        _ => 0,
    }
}

/// Performs the volatile intrinsic `instance` if its pointer lands in the
/// register window of a configured empty VirtIO MMIO transport, and returns
/// whether it did.
pub fn volatile_on_virtio_mmio_empty<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    instance: ty::Instance<'tcx>,
    args: &[OpTy<'tcx>],
    dest: &PlaceTy<'tcx>,
) -> InterpResult<'tcx, bool> {
    if this.machine.virtio_mmio_empty.is_empty() {
        return interp_ok(false);
    }
    let name = this.tcx.item_name(instance.def_id());
    let (ptr, size, value) = match name.as_str() {
        "volatile_load" | "unaligned_volatile_load" => {
            let [ptr] = args else { return interp_ok(false) };
            (this.read_pointer(ptr)?, dest.layout.size, None)
        }
        "volatile_store" | "unaligned_volatile_store" => {
            let [ptr, val] = args else { return interp_ok(false) };
            (this.read_pointer(ptr)?, val.layout.size, Some(val))
        }
        _ => return interp_ok(false),
    };
    let addr = ptr.addr().bytes();
    let end = addr.saturating_add(size.bytes());
    let Some(base) = this
        .machine
        .virtio_mmio_empty
        .iter()
        .copied()
        .find(|&base| end > base && addr < base + VIRTIO_MMIO_EMPTY_WINDOW)
    else {
        return interp_ok(false);
    };
    let offset = addr.wrapping_sub(base);
    let ty = match value {
        None => dest.layout.ty,
        Some(val) => val.layout.ty,
    };
    if addr < base
        || end > base + VIRTIO_MMIO_EMPTY_WINDOW
        || size.bytes() != 4
        || !offset.is_multiple_of(4)
        || !ty.is_integral()
    {
        throw_unsup_format!(
            "VirtIO MMIO transport at {base:#x}: a {}-byte access of type `{ty}` at {addr:#x}; only aligned 4-byte integer accesses to its registers are modelled",
            size.bytes()
        );
    }
    if value.is_none() {
        this.write_scalar(Scalar::from_uint(register_value(offset), size), dest)?;
    }
    interp_ok(true)
}
