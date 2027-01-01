//! A virtio entropy device (VIRTIO 1.3, section 5.4) on the virtio MMIO
//! transport (`virtio_mmio.rs`), at the physical address that a
//! `[[virtio_rng]]` entry of the KMiri config gives.
//!
//! It is QEMU's `virtio-rng-device` (`hw/virtio/virtio-rng.c`), as QEMU 11.1
//! presents it: one request queue of at most 8 entries, no configuration
//! space (reads there return all ones), and the features
//! `VIRTIO_F_VERSION_1`, `VIRTIO_RING_F_INDIRECT_DESC`,
//! `VIRTIO_RING_F_EVENT_IDX` and `VIRTIO_F_RING_RESET`; the driver may accept
//! version 1, indirect descriptors and queue reset (Asterinas' driver does),
//! and the transport reports it when the driver then uses one of them. It
//! may accept the event index as well. On a notification it fills the device-writable buffers of
//! every available request with random bytes and returns them, as QEMU does
//! once its entropy backend answers; QEMU answers later, here the device is
//! done when the notifying write returns. The bytes come from the
//! interpreter's random number generator, so `-Zmiri-seed` decides them.

use rand::Rng;
use serde::Deserialize;

use super::guest::guest_write;
use super::virtio::{
    F_EVENT_IDX, F_INDIRECT_DESC, F_RING_RESET, F_VERSION_1, Queue, VirtioDevice,
};
use crate::*;

const DEVICE_ID_ENTROPY: u32 = 4;

/// `[[virtio_rng]]` in the KMiri config.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VirtioRngConfigToml {
    /// The physical address of the register window, outside RAM.
    pub base_addr: u64,
    /// The number of its interrupt line (`irq.rs`).
    pub irq: u32,
    /// The nanoseconds from a notification until the device acts on it, as
    /// for `[[virtio_blk]]`.
    #[serde(default = "super::virtio::default_delay")]
    pub delay: u64,
}

pub struct VirtioRng;

impl VirtioDevice for VirtioRng {
    fn device_id(&self) -> u32 {
        DEVICE_ID_ENTROPY
    }

    fn features(&self) -> u64 {
        F_VERSION_1 | F_INDIRECT_DESC | F_EVENT_IDX | F_RING_RESET
    }

    /// Accepting indirect descriptors or queue reset only allows the driver
    /// to use them; using one is reported (`Queue::pop`, the transport). The
    /// event index is the core's (`VirtioCore::act`).
    fn modelled_features(&self) -> u64 {
        F_VERSION_1 | F_INDIRECT_DESC | F_EVENT_IDX | F_RING_RESET
    }

    fn queue_sizes(&self) -> &'static [u32] {
        &[8]
    }

    /// Every byte reads as 0xff.
    fn read_config(&self, _offset: u64, size: u64) -> u64 {
        u64::MAX >> (64 - 8 * size.min(8))
    }

    fn notify<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        _index: usize,
        queue: &mut Queue,
    ) -> InterpResult<'tcx> {
        while let Some(chain) = queue.pop(this)? {
            let mut written = 0u32;
            for desc in &chain.writable {
                let mut bytes = vec![0; desc.len as usize];
                this.machine.rng.get_mut().fill_bytes(&mut bytes);
                guest_write(this, desc.addr, &bytes)?;
                written += desc.len;
            }
            queue.push(this, chain.head, written)?;
        }
        interp_ok(())
    }
}
