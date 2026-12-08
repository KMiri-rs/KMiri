//! A virtio block device (VIRTIO 1.3, section 5.2 "Block Device") on the
//! virtio MMIO transport (`virtio_mmio.rs`), at the physical address that
//! `[virtio_blk]` in the KMiri config gives.
//!
//! It has what a driver needs to read and write sectors: the feature
//! `VIRTIO_F_VERSION_1` and no device-specific feature, one virtqueue of at
//! most 256 entries, and the requests `VIRTIO_BLK_T_IN` and
//! `VIRTIO_BLK_T_OUT` (any other completes with `VIRTIO_BLK_S_UNSUPP`). Its
//! interrupt line is `irq` if the config gives one; otherwise a driver must
//! poll for completion, as the used ring or the used-buffer bit of
//! `InterruptStatus` shows it. Requests complete `delay` ticks after the
//! driver notifies the queue (`virtio_mmio.rs`). A request's data must be
//! whole sectors, or it fails with `VIRTIO_BLK_S_IOERR`.
//!
//! The disk holds `capacity_sectors` sectors of 512 bytes. Byte `i` of the
//! disk is initially `i % 251`, so a read can be told from zeroed memory.

use serde::Deserialize;

use super::dma::{device_read, device_write};
use super::virtio::{Chain, F_VERSION_1, Queue, VirtioDevice};
use crate::*;

const DEVICE_ID_BLOCK: u32 = 2;
const T_IN: u32 = 0;
const T_OUT: u32 = 1;
const S_OK: u8 = 0;
const S_IOERR: u8 = 1;
const S_UNSUPP: u8 = 2;
const SECTOR_SIZE: u64 = 512;

#[derive(Clone, Debug, Deserialize)]
pub struct VirtioBlkConfigToml {
    /// The physical address of the register window, outside RAM.
    pub mmio_base: u64,
    pub capacity_sectors: u64,
    /// The interrupt line of the transport (`virtio_mmio.rs`), if connected.
    #[serde(default)]
    pub irq: Option<u32>,
    /// Ticks of the machine's time (`clock.rs`) from a notification to the
    /// completion of the requests; 0 completes them before the notifying
    /// store returns.
    #[serde(default)]
    pub delay: u64,
}

pub struct VirtioBlk {
    disk: Vec<u8>,
}

impl VirtioBlk {
    pub fn new(config: &VirtioBlkConfigToml) -> Self {
        Self::with_capacity(config.capacity_sectors)
    }

    /// A disk of `capacity_sectors` sectors.
    pub fn with_capacity(capacity_sectors: u64) -> Self {
        let size = capacity_sectors * SECTOR_SIZE;
        Self { disk: (0..size).map(|i| (i % 251) as u8).collect() }
    }

    /// Performs the request of `chain`, and returns the number of bytes
    /// written to its device-writable buffers.
    fn handle_request<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        chain: &Chain,
    ) -> InterpResult<'tcx, u32> {
        let (readable, writable) = (&chain.readable, &chain.writable);
        let mut out = Vec::new();
        for desc in readable {
            out.extend(device_read(this, desc.addr, desc.len as usize)?);
        }
        let writable_len: u64 = writable.iter().map(|d| u64::from(d.len)).sum();
        if out.len() < 16 || writable_len == 0 {
            throw_unsup_format!("virtio-mmio: a block request without a header or status byte");
        }
        let typ = u32::from_le_bytes(out[0..4].try_into().unwrap());
        let sector = u64::from_le_bytes(out[8..16].try_into().unwrap());
        let data_len = writable_len - 1;
        let start = sector.checked_mul(SECTOR_SIZE);
        let in_disk = |len: u64| {
            len.is_multiple_of(SECTOR_SIZE)
                && start
                    .and_then(|s| s.checked_add(len))
                    .is_some_and(|end| end <= self.disk.len() as u64)
        };
        let mut reply = Vec::new();
        let status = match typ {
            T_IN if in_disk(data_len) => {
                let s = start.unwrap() as usize;
                reply.extend_from_slice(&self.disk[s..s + data_len as usize]);
                S_OK
            }
            T_OUT if in_disk(out.len() as u64 - 16) => {
                let s = start.unwrap() as usize;
                self.disk[s..s + out.len() - 16].copy_from_slice(&out[16..]);
                S_OK
            }
            T_IN | T_OUT => S_IOERR,
            _ => S_UNSUPP,
        };
        // The data goes to the device-writable buffers before the status byte,
        // which is the last of them; on an error only the status is written.
        let status_at = writable_len - 1;
        let mut pos = 0u64;
        for desc in writable {
            let len = u64::from(desc.len);
            let data_end = (reply.len() as u64).min(pos + len);
            if data_end > pos {
                device_write(this, desc.addr, &reply[pos as usize..data_end as usize])?;
            }
            if (pos..pos + len).contains(&status_at) {
                device_write(this, desc.addr + (status_at - pos), &[status])?;
            }
            pos += len;
        }
        interp_ok(if status == S_OK && typ == T_IN { writable_len as u32 } else { 1 })
    }
}

impl VirtioDevice for VirtioBlk {
    fn device_id(&self) -> u32 {
        DEVICE_ID_BLOCK
    }

    fn features(&self) -> u64 {
        F_VERSION_1
    }

    fn queue_sizes(&self) -> &'static [u32] {
        &[256]
    }

    fn read_config(&self, offset: u64, size: u64) -> u64 {
        // `struct virtio_blk_config` starts with `le64 capacity`; the fields
        // after it belong to features this device does not offer.
        let config = (self.disk.len() as u64 / SECTOR_SIZE).to_le_bytes();
        let mut value = 0u64;
        for i in (0..size as usize).rev() {
            value = value << 8 | u64::from(config.get(offset as usize + i).copied().unwrap_or(0));
        }
        value
    }

    /// Completes every request the driver has made available.
    fn notify<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        _index: usize,
        queue: &mut Queue,
    ) -> InterpResult<'tcx> {
        while let Some(chain) = queue.pop(this)? {
            let written = self.handle_request(this, &chain)?;
            queue.push(this, chain.head, written)?;
        }
        interp_ok(())
    }
}
