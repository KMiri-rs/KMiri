//! A virtio block device (VIRTIO 1.3, section 5.2 "Block Device") on the
//! virtio MMIO transport (`virtio_mmio.rs`), at the physical address that a
//! `[[virtio_blk]]` entry of the KMiri config gives.
//!
//! It answers requests as QEMU's `virtio-blk-device` does
//! (`hw/block/virtio-blk.c`), on a disk in memory; the tests
//! `qemu-ref-riscv-virtio-blk*` compare the two. How a request is spread over
//! descriptors does not matter (section 2.7.4.1): the first 16 bytes that the
//! device may read are the header and the rest are the data to write; the last
//! byte that it may write is the status and the rest are the room for the data
//! to read. A chain without a whole header or without a status byte is
//! reported.
//!
//! The device offers `VIRTIO_F_VERSION_1` and `VIRTIO_BLK_F_FLUSH`. It carries
//! out `VIRTIO_BLK_T_IN`, `VIRTIO_BLK_T_OUT`, `VIRTIO_BLK_T_FLUSH`, which has
//! nothing to do, and `VIRTIO_BLK_T_GET_ID`: the disk has no serial number, so
//! the name it writes is one NUL and the rest of the buffer stays as it is.
//! Others complete with `VIRTIO_BLK_S_UNSUPP`; a read or write that is not
//! whole sectors, or lies beyond the disk, completes with
//! `VIRTIO_BLK_S_IOERR`. The used length is that of everything the device may
//! write in the chain, also when the request fails. One virtqueue of at most
//! 256 entries. Requests complete `delay` nanoseconds after the driver
//! notifies the queue.
//!
//! The disk holds `capacity_sectors` sectors of 512 bytes. Byte `i` of the
//! disk is initially `i % 251`, so a read can be told from zeroed memory. With
//! `file`, the disk starts as that disk image instead (QEMU's `-drive
//! file=...,format=raw`): as many sectors as the image fills if
//! `capacity_sectors` is not given, zeros after the image otherwise. Writes
//! stay in memory; the file is not changed.

use serde::Deserialize;
use virtio_bindings::bindings::virtio_blk::{
    VIRTIO_BLK_F_FLUSH, VIRTIO_BLK_S_IOERR, VIRTIO_BLK_S_OK, VIRTIO_BLK_S_UNSUPP,
    VIRTIO_BLK_T_FLUSH, VIRTIO_BLK_T_GET_ID, VIRTIO_BLK_T_IN, VIRTIO_BLK_T_OUT,
};

use super::guest::{guest_read, guest_write};
use super::virtio::{Desc, F_VERSION_1, Queue, VirtioDevice};
use crate::*;

const DEVICE_ID_BLOCK: u32 = 2;
const SECTOR_SIZE: u64 = 512;
/// `le32 type; le32 reserved; le64 sector`.
const HEADER_LEN: usize = 16;

/// `[[virtio_blk]]` in the KMiri config.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VirtioBlkConfigToml {
    /// The physical address of the register window, outside RAM.
    pub base_addr: u64,
    /// The number of its interrupt line (`irq.rs`).
    pub irq: u32,
    /// The size of the disk; with `file`, by default the size of the image.
    #[serde(default)]
    pub capacity_sectors: u64,
    /// A disk image that the disk starts with. A relative path is taken from
    /// the directory of the configuration file.
    #[serde(default)]
    pub file: Option<String>,
    #[serde(skip)]
    pub image: Option<Vec<u8>>,
    /// The nanoseconds (`clock.rs`) from a notification to the
    /// completion of the requests, by default `DEFAULT_DELAY`; 0 completes
    /// them before the notifying store returns.
    #[serde(default = "super::virtio::default_delay")]
    pub delay: u64,
}

/// Reads the disk image of a block device of the config in `dir`, and gives
/// the device the size of the image if the config gives none. The error is
/// the reason the disk is invalid.
pub fn load_disk_image(
    dir: &std::path::Path,
    file: &Option<String>,
    capacity_sectors: &mut u64,
    image: &mut Option<Vec<u8>>,
) -> Result<(), String> {
    let Some(file) = file else {
        return if *capacity_sectors == 0 {
            Err("a disk needs `capacity_sectors` or a `file`".to_owned())
        } else {
            Ok(())
        };
    };
    let path = dir.join(file);
    let bytes = std::fs::read(&path)
        .map_err(|err| format!("failed to read the disk image `{}`: {err}", path.display()))?;
    let sectors = (bytes.len() as u64).div_ceil(SECTOR_SIZE);
    if *capacity_sectors == 0 {
        *capacity_sectors = sectors;
    }
    if sectors == 0 || sectors > *capacity_sectors {
        return Err(format!(
            "the disk image `{}` holds {sectors} sectors: it must not be empty and must fit in `capacity_sectors`",
            path.display()
        ));
    }
    *image = Some(bytes);
    Ok(())
}

pub struct VirtioBlk {
    disk: Vec<u8>,
}

impl VirtioBlk {
    pub fn new(config: &VirtioBlkConfigToml) -> Self {
        Self::with_disk(config.capacity_sectors, config.image.as_deref())
    }

    /// A disk of `capacity_sectors` sectors that starts as `image`, or
    /// without one with byte `i` being `i % 251`.
    pub fn with_disk(capacity_sectors: u64, image: Option<&[u8]>) -> Self {
        let size = capacity_sectors * SECTOR_SIZE;
        let disk = match image {
            Some(image) => {
                let mut bytes = image.to_vec();
                bytes.resize(size as usize, 0);
                bytes
            }
            None => (0..size).map(|i| (i % 251) as u8).collect(),
        };
        Self { disk }
    }

    fn capacity_sectors(&self) -> u64 {
        self.disk.len() as u64 / SECTOR_SIZE
    }

    /// Carries out the request of a chain whose device-readable bytes are
    /// `header` and those in `data`, and whose device-writable ones are those
    /// in `room` and the status, which it returns.
    fn request<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        header: &[u8; HEADER_LEN],
        data: &[Desc],
        room: &[Desc],
    ) -> InterpResult<'tcx, u32> {
        let kind = u32::from_le_bytes(header[..4].try_into().unwrap());
        let sector = u64::from_le_bytes(header[8..].try_into().unwrap());
        interp_ok(match kind {
            VIRTIO_BLK_T_IN => {
                let Some(mut at) = self.position(sector, total_len(room)) else {
                    return interp_ok(VIRTIO_BLK_S_IOERR);
                };
                for desc in room {
                    let end = at + desc.len as usize;
                    guest_write(this, desc.addr, &self.disk[at..end])?;
                    at = end;
                }
                VIRTIO_BLK_S_OK
            }
            VIRTIO_BLK_T_OUT => {
                let Some(mut at) = self.position(sector, total_len(data)) else {
                    return interp_ok(VIRTIO_BLK_S_IOERR);
                };
                for desc in data {
                    let end = at + desc.len as usize;
                    let bytes = guest_read(this, desc.addr, desc.len as usize)?;
                    self.disk[at..end].copy_from_slice(&bytes);
                    at = end;
                }
                VIRTIO_BLK_S_OK
            }
            VIRTIO_BLK_T_FLUSH => VIRTIO_BLK_S_OK,
            VIRTIO_BLK_T_GET_ID => {
                if let Some(desc) = room.iter().find(|desc| desc.len > 0) {
                    guest_write(this, desc.addr, &[0])?;
                }
                VIRTIO_BLK_S_OK
            }
            _ => VIRTIO_BLK_S_UNSUPP,
        })
    }

    /// Where in the disk the `len` bytes from `sector` start, if they are
    /// whole sectors of it.
    fn position(&self, sector: u64, len: u64) -> Option<usize> {
        let end = sector.checked_add(len / SECTOR_SIZE)?;
        (len.is_multiple_of(SECTOR_SIZE) && end <= self.capacity_sectors())
            .then(|| (sector * SECTOR_SIZE) as usize)
    }
}

fn total_len(descs: &[Desc]) -> u64 {
    descs.iter().map(|desc| u64::from(desc.len)).sum()
}

/// Takes the first `HEADER_LEN` bytes off `readable`: reads them, and leaves
/// the rest. `None` if there are fewer.
fn take_header<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    readable: &mut [Desc],
) -> InterpResult<'tcx, Option<[u8; HEADER_LEN]>> {
    let mut header = Vec::with_capacity(HEADER_LEN);
    for desc in readable {
        if header.len() == HEADER_LEN {
            break;
        }
        let n = (HEADER_LEN - header.len()).min(desc.len as usize);
        header.extend(guest_read(this, desc.addr, n)?);
        desc.addr += n as u64;
        desc.len -= n as u32;
    }
    interp_ok(header.try_into().ok())
}

impl VirtioDevice for VirtioBlk {
    fn device_id(&self) -> u32 {
        DEVICE_ID_BLOCK
    }

    fn features(&self) -> u64 {
        F_VERSION_1 | 1 << VIRTIO_BLK_F_FLUSH
    }

    fn modelled_features(&self) -> u64 {
        self.features()
    }

    fn queue_sizes(&self) -> &'static [u32] {
        &[256]
    }

    fn read_config(&self, offset: u64, size: u64) -> u64 {
        // `struct virtio_blk_config` starts with `le64 capacity`; the fields
        // after it belong to features this device does not offer.
        let config = self.capacity_sectors().to_le_bytes();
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
        while let Some(mut chain) = queue.pop(this)? {
            let written = total_len(&chain.writable) as u32;
            let header = take_header(this, &mut chain.readable)?;
            let (Some(header), Some(status)) =
                (header, chain.writable.last_mut().filter(|desc| desc.len > 0))
            else {
                throw_unsup_format!(
                    "virtio-blk: the chain at {} is not a block request, which has a header of {HEADER_LEN} device-readable bytes and ends in a device-writable status byte",
                    chain.head
                );
            };
            status.len -= 1;
            let status = status.addr + u64::from(status.len);
            let result = self.request(this, &header, &chain.readable, &chain.writable)?;
            guest_write(this, status, &[result as u8])?;
            queue.push(this, chain.head, written)?;
        }
        interp_ok(())
    }
}
