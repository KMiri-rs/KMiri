//! A virtio block device (VIRTIO 1.3, section 5.2 "Block Device") on the
//! virtio MMIO transport (`virtio_mmio.rs`), at the physical address that
//! `[virtio_blk]` in the KMiri config gives, or on PCI (`virtio_pci.rs`).
//!
//! The requests are parsed and carried out by rust-vmm's `virtio-blk`
//! (`Request::parse`, `StdIoBackend`), on a disk in memory, with its DMA
//! through `guest.rs`. The device offers `VIRTIO_F_VERSION_1` and no
//! device-specific feature, so a driver may use `VIRTIO_BLK_T_IN` and
//! `VIRTIO_BLK_T_OUT` (others complete with `VIRTIO_BLK_S_UNSUPP`); a
//! request whose data is not whole sectors, or lies beyond the disk, completes
//! with `VIRTIO_BLK_S_IOERR`. A chain that is not a block request (no header,
//! no status descriptor) is reported. One virtqueue of at most 256 entries.
//! Its interrupt line is `irq` if the config gives one; requests complete
//! `delay` ticks after the driver notifies the queue.
//!
//! The disk holds `capacity_sectors` sectors of 512 bytes. Byte `i` of the
//! disk is initially `i % 251`, so a read can be told from zeroed memory. With
//! `file`, the disk starts as that disk image instead (QEMU's `-drive
//! file=...,format=raw`): as many sectors as the image fills if
//! `capacity_sectors` is not given, zeros after the image otherwise. Writes
//! stay in memory; the file is not changed.

use serde::Deserialize;

use std::io::{self, Cursor, Seek, SeekFrom};

use virtio_blk::request::Request;
use virtio_blk::stdio_executor::StdIoBackend;
use virtio_queue::QueueT;
use vm_memory::bitmap::BitmapSlice;
use vm_memory::{ReadVolatile, VolatileMemoryError, VolatileSlice, WriteVolatile};
use vmm_sys_util::file_traits::FileSync;
use vmm_sys_util::write_zeroes::{PunchHole, WriteZeroesAt};

use super::virtio::{F_VERSION_1, NOT_ACCEPTED_INDIRECT, Queue, VirtioDevice, uses_indirect};
use crate::*;

const DEVICE_ID_BLOCK: u32 = 2;
const SECTOR_SIZE: u64 = 512;

#[derive(Clone, Debug, Deserialize)]
pub struct VirtioBlkConfigToml {
    /// The physical address of the register window, outside RAM.
    pub mmio_base: u64,
    /// The size of the disk; with `file`, by default the size of the image.
    #[serde(default)]
    pub capacity_sectors: u64,
    /// A disk image that the disk starts with. A relative path is taken from
    /// the directory of the configuration file.
    #[serde(default)]
    pub file: Option<String>,
    #[serde(skip)]
    pub image: Option<Vec<u8>>,
    /// The interrupt line of the transport (`virtio_mmio.rs`), if connected.
    #[serde(default)]
    pub irq: Option<u32>,
    /// Ticks of the machine's time (`clock.rs`) from a notification to the
    /// completion of the requests; 0 completes them before the notifying
    /// store returns.
    #[serde(default)]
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

/// The disk, as the file `StdIoBackend` expects.
#[derive(Debug)]
pub struct Disk(Cursor<Vec<u8>>);

impl ReadVolatile for Disk {
    fn read_volatile<B: BitmapSlice>(
        &mut self,
        buf: &mut VolatileSlice<'_, B>,
    ) -> Result<usize, VolatileMemoryError> {
        self.0.read_volatile(buf)
    }
}

impl WriteVolatile for Disk {
    fn write_volatile<B: BitmapSlice>(
        &mut self,
        buf: &VolatileSlice<'_, B>,
    ) -> Result<usize, VolatileMemoryError> {
        let pos = self.0.position();
        let mut cursor = Cursor::new(self.0.get_mut().as_mut_slice());
        cursor.set_position(pos);
        let n = cursor.write_volatile(buf)?;
        self.0.set_position(pos + n as u64);
        Ok(n)
    }
}

impl Seek for Disk {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.0.seek(pos)
    }
}

impl FileSync for Disk {
    fn fsync(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl PunchHole for Disk {
    fn punch_hole(&mut self, offset: u64, length: u64) -> io::Result<()> {
        self.write_zeroes_at(offset, length as usize).map(drop)
    }
}

impl WriteZeroesAt for Disk {
    fn write_zeroes_at(&mut self, offset: u64, length: usize) -> io::Result<usize> {
        let disk = self.0.get_mut();
        let start = (offset as usize).min(disk.len());
        let end = start.saturating_add(length).min(disk.len());
        disk[start..end].fill(0);
        Ok(end - start)
    }
}

pub struct VirtioBlk {
    disk: StdIoBackend<Disk>,
}

impl VirtioBlk {
    pub fn new(config: &VirtioBlkConfigToml) -> Self {
        Self::with_disk(config.capacity_sectors, config.image.as_deref())
    }

    /// A disk of `capacity_sectors` sectors that starts as `image`, or
    /// without one with byte `i` being `i % 251`.
    pub fn with_disk(capacity_sectors: u64, image: Option<&[u8]>) -> Self {
        let size = capacity_sectors * SECTOR_SIZE;
        let bytes = match image {
            Some(image) => {
                let mut bytes = image.to_vec();
                bytes.resize(size as usize, 0);
                bytes
            }
            None => (0..size).map(|i| (i % 251) as u8).collect(),
        };
        // No device-specific feature: flush, discard and write zeroes stay
        // unsupported, as before.
        let disk = StdIoBackend::new(Disk(Cursor::new(bytes)), 0)
            .expect("seeking to the end of a disk in memory works");
        Self { disk }
    }

    fn capacity_sectors(&self) -> u64 {
        self.disk.inner().0.get_ref().len() as u64 / SECTOR_SIZE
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
        let disk = &mut self.disk;
        let indirect = queue.indirect;
        queue.with_ring(this, "virtio-blk", |ring, guest| {
            let mut used = false;
            while let Some(mut chain) = ring.pop_descriptor_chain(guest) {
                let head = chain.head_index();
                if !indirect && uses_indirect(ring, guest, head) {
                    return Err(format!("{NOT_ACCEPTED_INDIRECT}, at {head}"));
                }
                // A chain `virtio-queue` cut short (a descriptor index past the
                // table, a loop) ends in a descriptor that has a next one, which
                // `Request::parse` refuses (`DescriptorChainTooShort`).
                let request = Request::parse(&mut chain)
                    .map_err(|error| format!("the chain at {head} is not a block request: {error}"))?;
                let written = disk
                    .process_request(guest, &request)
                    .map_err(|error| format!("the request at {head}: {error:?}"))?;
                ring.add_used(guest, head, written)
                    .map_err(|error| format!("returning the chain at {head}: {error}"))?;
                used = true;
            }
            Ok(used)
        })
    }
}
