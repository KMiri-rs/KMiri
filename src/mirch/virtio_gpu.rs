//! A virtio GPU device (VIRTIO 1.3, section 5.7) on the virtio MMIO
//! transport (`virtio_mmio.rs`), at the physical address that a
//! `[[virtio_gpu]]` entry of the KMiri config gives.
//!
//! It is QEMU's `virtio-gpu-device` (`hw/display/virtio-gpu.c`) as QEMU 11.1
//! presents it with its default properties: 2D only (no virgl, no blob
//! resources), one scanout whose preferred mode is 1280x800, the features
//! `VIRTIO_GPU_F_EDID`, `VIRTIO_F_VERSION_1`, `VIRTIO_RING_F_INDIRECT_DESC`,
//! `VIRTIO_RING_F_EVENT_IDX` and `VIRTIO_F_RING_RESET` (only version 1 may be
//! accepted here), a control queue of at most 64 entries and a cursor queue
//! of at most 16. The configuration space holds `events_read`, which stays 0
//! (QEMU sets it when a display window changes size, and KMiri has none),
//! `events_clear`, `num_scanouts` (1) and `num_capsets` (0).
//!
//! The control queue runs the 2D commands with QEMU's checks and error
//! responses. A resource is host memory, zero-filled as QEMU's images are.
//! `RESOURCE_ATTACH_BACKING` maps the guest memory the driver gives, as QEMU
//! does (`address_space_map`): RAM stays mapped, and `TRANSFER_TO_HOST_2D`
//! reads it at that moment as a device read (`dma.rs`), so a reference the
//! kernel holds to the backing is checked against that read. Other memory
//! goes through a bounce buffer, read when it is mapped and kept until it is
//! unmapped, with QEMU's limit of 4096 bytes mapped this way at a time. Memory
//! that no allocation of the interpreter holds, in pages that the kernel has
//! not taken, is taken for memory that nothing is assigned to, which reads as
//! 0 in QEMU. KMiri's memory map may count such memory as RAM (its default
//! one counts all of it), which QEMU would map directly; it too reads as 0
//! until the kernel takes it, so only the limit differs. Reading a device's
//! registers this way is not modelled. QEMU runs a command when the driver notifies
//! the queue; here the response is written before the notifying write
//! returns. Not modelled, and reported as unsupported: `GET_EDID` and the
//! cursor queue.
//!
//! `screendump`, if given, is a file that always holds what QEMU's
//! `screendump` monitor command would write while the scanout is enabled: the
//! scanout as a PPM image (`ppm_save` in `ui/ui-qmp-cmds.c`). It is rewritten
//! when the scanout or its pixels change.

use std::path::PathBuf;

use serde::Deserialize;

use super::dma::{device_read, device_write};
use super::bus::overlaps_device;
use super::dma::overlaps_allocation;
use super::physical_mem::pages_unused;
use super::virtio::{
    Desc, F_EVENT_IDX, F_INDIRECT_DESC, F_RING_RESET, F_VERSION_1, Queue, VirtioDevice,
};
use crate::*;

const DEVICE_ID_GPU: u32 = 16;
const F_EDID: u64 = 1 << 1;
const FLAG_FENCE: u32 = 1;
/// The size of `struct virtio_gpu_ctrl_hdr`.
const HDR: u64 = 24;

const CMD_GET_DISPLAY_INFO: u32 = 0x0100;
const CMD_RESOURCE_CREATE_2D: u32 = 0x0101;
const CMD_RESOURCE_UNREF: u32 = 0x0102;
const CMD_SET_SCANOUT: u32 = 0x0103;
const CMD_RESOURCE_FLUSH: u32 = 0x0104;
const CMD_TRANSFER_TO_HOST_2D: u32 = 0x0105;
const CMD_RESOURCE_ATTACH_BACKING: u32 = 0x0106;
const CMD_RESOURCE_DETACH_BACKING: u32 = 0x0107;
const CMD_GET_EDID: u32 = 0x010a;
const CMD_RESOURCE_CREATE_BLOB: u32 = 0x010c;
const CMD_SET_SCANOUT_BLOB: u32 = 0x010d;

const RESP_OK_NODATA: u32 = 0x1100;
const RESP_OK_DISPLAY_INFO: u32 = 0x1101;
const RESP_ERR_UNSPEC: u32 = 0x1200;
const RESP_ERR_OUT_OF_MEMORY: u32 = 0x1201;
const RESP_ERR_INVALID_SCANOUT_ID: u32 = 0x1202;
const RESP_ERR_INVALID_RESOURCE_ID: u32 = 0x1203;
const RESP_ERR_INVALID_PARAMETER: u32 = 0x1205;

/// QEMU's `xres` and `yres` defaults: the mode `GET_DISPLAY_INFO` reports.
const XRES: u32 = 1280;
const YRES: u32 = 800;
/// QEMU's `max_hostmem` default: the host memory resources may take together.
const MAX_HOSTMEM: u64 = 256 << 20;
/// QEMU's `DEFAULT_MAX_BOUNCE_BUFFER_SIZE`: how much memory other than RAM
/// may be mapped at a time. QEMU counts it for the address space, which every
/// device on the board shares; only this device maps memory for long here.
const MAX_BOUNCE: u64 = 4096;
/// `VIRTIO_GPU_MAX_SCANOUTS`: the modes in a `GET_DISPLAY_INFO` response.
const MAX_SCANOUTS: usize = 16;
/// Every format QEMU takes has 4 bytes per pixel.
const BPP: u32 = 4;

/// `[[virtio_gpu]]` in the KMiri config.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VirtioGpuConfigToml {
    /// The physical address of the register window, outside RAM.
    pub base_addr: u64,
    /// The number of its interrupt line (`irq.rs`).
    pub irq: u32,
    /// The nanoseconds from a notification until the device acts on it, as
    /// for `[[virtio_blk]]`.
    #[serde(default = "super::virtio::default_delay")]
    pub delay: u64,
    /// Where to keep the image of the scanout, if anywhere.
    #[serde(default)]
    pub screendump: Option<PathBuf>,
}

struct Resource {
    id: u32,
    width: u32,
    height: u32,
    /// Where red, green and blue are in the 4 bytes of a pixel.
    rgb: [usize; 3],
    stride: u32,
    hostmem: u64,
    data: Vec<u8>,
    /// The attached guest memory, as QEMU maps it. Empty when nothing is
    /// attached.
    backing: Vec<Piece>,
}

/// A piece of mapped guest memory.
#[derive(Clone)]
enum Piece {
    /// RAM, read when the device reads it.
    Ram { addr: u64, len: u64 },
    /// A bounce buffer: memory other than RAM, as it read when mapped.
    Bounce(Vec<u8>),
}

impl Piece {
    fn len(&self) -> u64 {
        match self {
            Piece::Ram { len, .. } => *len,
            Piece::Bounce(bytes) => bytes.len() as u64,
        }
    }
}

/// The enabled scanout: a rectangle of a resource.
struct Scanout {
    resource_id: u32,
    width: u32,
    height: u32,
    /// The byte offset of the rectangle's first pixel in the resource.
    offset: u32,
}

pub struct VirtioGpu {
    /// Newest first, as QEMU's list.
    resources: Vec<Resource>,
    hostmem: u64,
    /// The bytes in bounce buffers.
    bounce: u64,
    scanout: Option<Scanout>,
    screendump: Option<PathBuf>,
}

impl VirtioGpu {
    pub fn new(config: &VirtioGpuConfigToml) -> Self {
        VirtioGpu {
            resources: Vec::new(),
            hostmem: 0,
            bounce: 0,
            scanout: None,
            screendump: config.screendump.clone(),
        }
    }

    fn find(&self, id: u32) -> Option<usize> {
        self.resources.iter().position(|res| res.id == id)
    }

    /// `virtio_gpu_find_check_resource`.
    fn find_check(&self, id: u32, require_backing: bool) -> Result<usize, u32> {
        let index = self.find(id).ok_or(RESP_ERR_INVALID_RESOURCE_ID)?;
        if require_backing && self.resources[index].backing.is_empty() {
            return Err(RESP_ERR_UNSPEC);
        }
        Ok(index)
    }

    /// Runs the command of `chain`, writes the response and returns its length.
    fn command<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        readable: &[Desc],
        writable: &[Desc],
    ) -> InterpResult<'tcx, u32> {
        let Some(hdr) = fill(this, readable, HDR)? else {
            return respond(this, writable, None, nodata(RESP_ERR_INVALID_PARAMETER));
        };
        let cmd_type = u32_at(&hdr, 0);
        let response = match cmd_type {
            CMD_GET_DISPLAY_INFO => Ok(display_info()),
            CMD_RESOURCE_CREATE_2D => self.resource_create_2d(this, readable)?,
            CMD_RESOURCE_UNREF => self.resource_unref(this, readable)?,
            CMD_SET_SCANOUT => self.set_scanout(this, readable)?,
            CMD_RESOURCE_FLUSH => self.resource_flush(this, readable)?,
            CMD_TRANSFER_TO_HOST_2D => self.transfer_to_host_2d(this, readable)?,
            CMD_RESOURCE_ATTACH_BACKING => self.resource_attach_backing(this, readable)?,
            CMD_RESOURCE_DETACH_BACKING => self.resource_detach_backing(this, readable)?,
            CMD_GET_EDID => throw_unsup_format!("virtio-gpu: `GET_EDID` is not modelled"),
            CMD_RESOURCE_CREATE_BLOB | CMD_SET_SCANOUT_BLOB => Err(RESP_ERR_INVALID_PARAMETER),
            _ => Err(RESP_ERR_UNSPEC),
        };
        let response = response.unwrap_or_else(nodata);
        respond(this, writable, Some(&hdr), response)
    }

    fn resource_create_2d<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        readable: &[Desc],
    ) -> InterpResult<'tcx, Result<Vec<u8>, u32>> {
        let Some(cmd) = fill(this, readable, HDR + 16)? else {
            return interp_ok(Err(RESP_ERR_INVALID_PARAMETER));
        };
        let (id, format, width, height) =
            (u32_at(&cmd, 24), u32_at(&cmd, 28), u32_at(&cmd, 32), u32_at(&cmd, 36));
        if id == 0 || self.find(id).is_some() {
            return interp_ok(Err(RESP_ERR_INVALID_RESOURCE_ID));
        }
        let Some(rgb) = rgb_of(format) else {
            return interp_ok(Err(RESP_ERR_INVALID_PARAMETER));
        };
        // `calc_image_hostmem`: rows padded to 32 bits.
        let stride = (u64::from(width) * 32 + 0x1f) >> 5 << 2;
        let hostmem = u64::from(height) * stride;
        if hostmem > u64::from(u32::MAX) || hostmem + self.hostmem >= MAX_HOSTMEM {
            return interp_ok(Err(RESP_ERR_OUT_OF_MEMORY));
        }
        self.resources.insert(0, Resource {
            id,
            width,
            height,
            rgb,
            stride: stride as u32,
            hostmem,
            data: vec![0; hostmem as usize],
            backing: Vec::new(),
        });
        self.hostmem += hostmem;
        interp_ok(Ok(nodata(RESP_OK_NODATA)))
    }

    fn resource_unref<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        readable: &[Desc],
    ) -> InterpResult<'tcx, Result<Vec<u8>, u32>> {
        let Some(cmd) = fill(this, readable, HDR + 8)? else {
            return interp_ok(Err(RESP_ERR_INVALID_PARAMETER));
        };
        let Some(index) = self.find(u32_at(&cmd, 24)) else {
            return interp_ok(Err(RESP_ERR_INVALID_RESOURCE_ID));
        };
        let res = self.resources.remove(index);
        self.unmap(&res.backing);
        if self.scanout.as_ref().is_some_and(|scanout| scanout.resource_id == res.id) {
            self.scanout = None;
        }
        self.hostmem -= res.hostmem;
        interp_ok(Ok(nodata(RESP_OK_NODATA)))
    }

    fn set_scanout<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        readable: &[Desc],
    ) -> InterpResult<'tcx, Result<Vec<u8>, u32>> {
        let Some(cmd) = fill(this, readable, HDR + 24)? else {
            return interp_ok(Err(RESP_ERR_INVALID_PARAMETER));
        };
        let (x, y, width, height) = rect_at(&cmd, 24);
        let (scanout_id, resource_id) = (u32_at(&cmd, 40), u32_at(&cmd, 44));
        if scanout_id >= 1 {
            return interp_ok(Err(RESP_ERR_INVALID_SCANOUT_ID));
        }
        if resource_id == 0 {
            self.scanout = None;
            return interp_ok(Ok(nodata(RESP_OK_NODATA)));
        }
        let index = match self.find_check(resource_id, true) {
            Ok(index) => index,
            Err(error) => return interp_ok(Err(error)),
        };
        let res = &self.resources[index];
        // `virtio_gpu_check_scanout_bounds`.
        if width < 16
            || height < 16
            || u64::from(x) + u64::from(width) > u64::from(res.width)
            || u64::from(y) + u64::from(height) > u64::from(res.height)
        {
            return interp_ok(Err(RESP_ERR_INVALID_PARAMETER));
        }
        let offset = x.wrapping_mul(BPP).wrapping_add(y.wrapping_mul(res.stride));
        self.scanout = Some(Scanout { resource_id, width, height, offset });
        self.screendump(resource_id)?;
        interp_ok(Ok(nodata(RESP_OK_NODATA)))
    }

    fn resource_flush<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        readable: &[Desc],
    ) -> InterpResult<'tcx, Result<Vec<u8>, u32>> {
        let Some(cmd) = fill(this, readable, HDR + 24)? else {
            return interp_ok(Err(RESP_ERR_INVALID_PARAMETER));
        };
        let rect = rect_at(&cmd, 24);
        let index = match self.find_check(u32_at(&cmd, 40), false) {
            Ok(index) => index,
            Err(error) => return interp_ok(Err(error)),
        };
        if out_of_bounds(rect, &self.resources[index]) {
            return interp_ok(Err(RESP_ERR_INVALID_PARAMETER));
        }
        // Flushing updates QEMU's display window; a screendump does not wait
        // for it.
        interp_ok(Ok(nodata(RESP_OK_NODATA)))
    }

    fn transfer_to_host_2d<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        readable: &[Desc],
    ) -> InterpResult<'tcx, Result<Vec<u8>, u32>> {
        let Some(cmd) = fill(this, readable, HDR + 32)? else {
            return interp_ok(Err(RESP_ERR_INVALID_PARAMETER));
        };
        let rect = rect_at(&cmd, 24);
        let offset = u64_at(&cmd, 40);
        let resource_id = u32_at(&cmd, 48);
        let index = match self.find_check(resource_id, true) {
            Ok(index) => index,
            Err(error) => return interp_ok(Err(error)),
        };
        if out_of_bounds(rect, &self.resources[index]) {
            return interp_ok(Err(RESP_ERR_INVALID_PARAMETER));
        }
        let (x, y, width, height) = rect;
        let res = &self.resources[index];
        let (stride, backing) = (res.stride, res.backing.clone());
        // QEMU computes the offsets in 32 bits.
        let copies: Vec<(u32, u32, u32)> = if x != 0 || width != res.width {
            (0..height)
                .map(|h| {
                    let src = (offset as u32).wrapping_add(stride.wrapping_mul(h));
                    let dst = y.wrapping_add(h).wrapping_mul(stride).wrapping_add(x * BPP);
                    (src, dst, width * BPP)
                })
                .collect()
        } else {
            vec![(offset as u32, y.wrapping_mul(stride), stride.wrapping_mul(height))]
        };
        for (src, dst, len) in copies {
            let bytes = gather(this, &backing, u64::from(src), u64::from(len))?;
            let dst = dst as usize;
            self.resources[index].data[dst..dst + bytes.len()].copy_from_slice(&bytes);
        }
        self.screendump(resource_id)?;
        interp_ok(Ok(nodata(RESP_OK_NODATA)))
    }

    fn resource_attach_backing<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        readable: &[Desc],
    ) -> InterpResult<'tcx, Result<Vec<u8>, u32>> {
        let Some(cmd) = fill(this, readable, HDR + 8)? else {
            return interp_ok(Err(RESP_ERR_INVALID_PARAMETER));
        };
        let (resource_id, entries) = (u32_at(&cmd, 24), u32_at(&cmd, 28));
        let Some(index) = self.find(resource_id) else {
            return interp_ok(Err(RESP_ERR_INVALID_RESOURCE_ID));
        };
        if !self.resources[index].backing.is_empty() || entries > 16384 {
            return interp_ok(Err(RESP_ERR_UNSPEC));
        }
        let size = 16 * u64::from(entries);
        let table = gather(this, &sg(readable), HDR + 8, size)?;
        if table.len() as u64 != size {
            return interp_ok(Err(RESP_ERR_UNSPEC));
        }
        let mut backing = Vec::new();
        for entry in table.chunks_exact(16) {
            let (addr, len) = (u64_at(entry, 0), u64::from(u32_at(entry, 8)));
            match self.map(this, addr, len)? {
                Some(piece) => backing.push(piece),
                None => {
                    self.unmap(&backing);
                    return interp_ok(Err(RESP_ERR_UNSPEC));
                }
            }
        }
        self.resources[index].backing = backing;
        interp_ok(Ok(nodata(RESP_OK_NODATA)))
    }

    fn resource_detach_backing<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        readable: &[Desc],
    ) -> InterpResult<'tcx, Result<Vec<u8>, u32>> {
        let Some(cmd) = fill(this, readable, HDR + 8)? else {
            return interp_ok(Err(RESP_ERR_INVALID_PARAMETER));
        };
        let index = match self.find_check(u32_at(&cmd, 24), true) {
            Ok(index) => index,
            Err(error) => return interp_ok(Err(error)),
        };
        let backing = std::mem::take(&mut self.resources[index].backing);
        self.unmap(&backing);
        interp_ok(Ok(nodata(RESP_OK_NODATA)))
    }

    /// `dma_memory_map` of the `len` bytes at `addr` for the device to read;
    /// `None` if it fails.
    fn map<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        addr: u64,
        len: u64,
    ) -> InterpResult<'tcx, Option<Piece>> {
        let Some(end) = addr.checked_add(len) else {
            throw_unsup_format!("virtio-gpu: backing at {addr:#x} wraps around");
        };
        if len == 0 {
            return interp_ok(None);
        }
        if overlaps_device(&this.machine, addr, len) {
            throw_unsup_format!(
                "virtio-gpu: backing at {addr:#x} on device registers is not modelled"
            );
        }
        if overlaps_allocation(this, addr, end) || !pages_unused(addr, end) {
            return interp_ok(Some(Piece::Ram { addr, len }));
        }
        if len > MAX_BOUNCE - self.bounce {
            // QEMU maps what fits, and the rest fails.
            throw_unsup_format!(
                "virtio-gpu: backing at {addr:#x} that fills the bounce buffers is not modelled"
            );
        }
        self.bounce += len;
        interp_ok(Some(Piece::Bounce(vec![0; len as usize])))
    }

    /// `virtio_gpu_cleanup_mapping_iov`.
    fn unmap(&mut self, backing: &[Piece]) {
        for piece in backing {
            if let Piece::Bounce(bytes) = piece {
                self.bounce -= bytes.len() as u64;
            }
        }
    }

    /// Rewrites the screendump file if resource `resource_id` is on the scanout.
    fn screendump<'tcx>(&self, resource_id: u32) -> InterpResult<'tcx> {
        let (Some(path), Some(scanout)) = (&self.screendump, &self.scanout) else {
            return interp_ok(());
        };
        if scanout.resource_id != resource_id {
            return interp_ok(());
        }
        let res = &self.resources[self.find(resource_id).unwrap()];
        let (width, height) = (scanout.width as usize, scanout.height as usize);
        // `ppm_save`: each row as a line of `PIXMAN_BE_r8g8b8`, padded with
        // zeros to 32 bits.
        let line = (width * 24).div_ceil(32) * 4;
        let mut image = format!("P6\n{width} {height}\n255\n").into_bytes();
        for row in 0..height {
            let start = image.len();
            for column in 0..width {
                let pixel = scanout.offset as usize + row * res.stride as usize + column * 4;
                image.extend(res.rgb.map(|byte| res.data[pixel + byte]));
            }
            image.resize(start + line, 0);
        }
        if let Err(error) = std::fs::write(path, image) {
            throw_unsup_format!(
                "virtio-gpu: cannot write the screendump to `{}`: {error}",
                path.display()
            );
        }
        interp_ok(())
    }
}

impl VirtioDevice for VirtioGpu {
    fn device_id(&self) -> u32 {
        DEVICE_ID_GPU
    }

    fn features(&self) -> u64 {
        F_EDID | F_VERSION_1 | F_INDIRECT_DESC | F_EVENT_IDX | F_RING_RESET
    }

    fn queue_sizes(&self) -> &'static [u32] {
        &[64, 16]
    }

    /// `struct virtio_gpu_config`; a read that does not fit in it gives all
    /// ones, as in QEMU.
    fn read_config(&self, offset: u64, size: u64) -> u64 {
        let size = size.min(8);
        let config = [0u32, 0, 1, 0];
        if offset + size > 16 {
            return u64::MAX >> (64 - 8 * size);
        }
        let bytes: Vec<u8> = config.iter().flat_map(|field| field.to_le_bytes()).collect();
        let mut value = [0; 8];
        value[..size as usize].copy_from_slice(&bytes[offset as usize..(offset + size) as usize]);
        u64::from_le_bytes(value)
    }

    fn reset(&mut self) {
        self.resources.clear();
        self.hostmem = 0;
        self.bounce = 0;
        self.scanout = None;
    }

    fn notify<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        index: usize,
        queue: &mut Queue,
    ) -> InterpResult<'tcx> {
        if index != 0 {
            throw_unsup_format!("virtio-gpu: the cursor queue is not modelled");
        }
        while let Some(chain) = queue.pop(this)? {
            let written = self.command(this, &chain.readable, &chain.writable)?;
            queue.push(this, chain.head, written)?;
        }
        interp_ok(())
    }
}

/// Byte offsets of red, green and blue in a pixel of a virtio GPU format, as
/// QEMU's pixman format for it lays the pixel out in memory.
fn rgb_of(format: u32) -> Option<[usize; 3]> {
    match format {
        // B8G8R8A8, B8G8R8X8
        1 | 2 => Some([2, 1, 0]),
        // A8R8G8B8, X8R8G8B8
        3 | 4 => Some([1, 2, 3]),
        // R8G8B8A8, R8G8B8X8
        67 | 134 => Some([0, 1, 2]),
        // X8B8G8R8, A8B8G8R8
        68 | 121 => Some([3, 2, 1]),
        _ => None,
    }
}

/// QEMU's check of a transfer or flush rectangle, in 32 bits.
fn out_of_bounds((x, y, width, height): (u32, u32, u32, u32), res: &Resource) -> bool {
    x > res.width
        || y > res.height
        || width > res.width
        || height > res.height
        || x.wrapping_add(width) > res.width
        || y.wrapping_add(height) > res.height
}

fn sg(descs: &[Desc]) -> Vec<Piece> {
    descs.iter().map(|desc| Piece::Ram { addr: desc.addr, len: u64::from(desc.len) }).collect()
}

/// `VIRTIO_GPU_FILL_CMD`: the first `len` bytes of the request, if it has
/// that many.
fn fill<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    readable: &[Desc],
    len: u64,
) -> InterpResult<'tcx, Option<Vec<u8>>> {
    let bytes = gather(this, &sg(readable), 0, len)?;
    interp_ok((bytes.len() as u64 == len).then_some(bytes))
}

/// `iov_to_buf`: up to `len` bytes at `offset` in the memory that `pieces`
/// make up, read as the device reads them.
fn gather<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    pieces: &[Piece],
    offset: u64,
    len: u64,
) -> InterpResult<'tcx, Vec<u8>> {
    let mut out = Vec::new();
    let mut start = 0u64;
    for piece in pieces {
        let at = offset + out.len() as u64;
        let end = start + piece.len();
        if out.len() as u64 == len {
            break;
        }
        if at < end {
            let skip = at - start;
            let n = (piece.len() - skip).min(len - out.len() as u64);
            match piece {
                Piece::Ram { addr, .. } => out.extend(device_read(this, addr + skip, n as usize)?),
                Piece::Bounce(bytes) =>
                    out.extend_from_slice(&bytes[skip as usize..(skip + n) as usize]),
            }
        }
        start = end;
    }
    interp_ok(out)
}

/// `virtio_gpu_ctrl_response`: writes `response`, with the fence of the
/// command's header `hdr` if it asks for one, to the device-writable buffers,
/// as far as they go, and returns the bytes written.
fn respond<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    writable: &[Desc],
    hdr: Option<&[u8]>,
    mut response: Vec<u8>,
) -> InterpResult<'tcx, u32> {
    if let Some(hdr) = hdr
        && u32_at(hdr, 4) & FLAG_FENCE != 0
    {
        let flags = u32_at(&response, 4) | FLAG_FENCE;
        response[4..8].copy_from_slice(&flags.to_le_bytes());
        response[8..20].copy_from_slice(&hdr[8..20]);
    }
    let mut written = 0;
    for desc in writable {
        let n = (desc.len as usize).min(response.len() - written);
        if n == 0 {
            break;
        }
        device_write(this, desc.addr, &response[written..written + n])?;
        written += n;
    }
    interp_ok(written as u32)
}

/// A response that is only a header of type `resp_type`.
fn nodata(resp_type: u32) -> Vec<u8> {
    let mut response = vec![0; HDR as usize];
    response[..4].copy_from_slice(&resp_type.to_le_bytes());
    response
}

/// `struct virtio_gpu_resp_display_info`: scanout 0 enabled at QEMU's mode.
fn display_info() -> Vec<u8> {
    let mut response = nodata(RESP_OK_DISPLAY_INFO);
    response.resize(HDR as usize + 24 * MAX_SCANOUTS, 0);
    let mode = HDR as usize;
    response[mode + 8..mode + 12].copy_from_slice(&XRES.to_le_bytes());
    response[mode + 12..mode + 16].copy_from_slice(&YRES.to_le_bytes());
    response[mode + 16..mode + 20].copy_from_slice(&1u32.to_le_bytes());
    response
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn u64_at(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}

/// A `struct virtio_gpu_rect` at `offset`: x, y, width, height.
fn rect_at(bytes: &[u8], offset: usize) -> (u32, u32, u32, u32) {
    (
        u32_at(bytes, offset),
        u32_at(bytes, offset + 4),
        u32_at(bytes, offset + 8),
        u32_at(bytes, offset + 12),
    )
}
