//! Shared fixture for the `virtio-gpu` tests: a minimal driver for the GPU of
//! `virtio-gpu.toml` (virtio-mmio version 2, control queue 0 of 4 entries),
//! on top of the `physical_copy` fixture. The rings are on untyped pages at
//! `RINGS`; a command and its response are on the page at `CMD`.

#![allow(dead_code)]

#[path = "physical_copy.rs"]
mod physical_copy;

pub use physical_copy::*;

unsafe extern "Rust" {
    pub fn kern_miri_mmio_read(ptr: *const u8, size: usize) -> u64;
    pub fn kern_miri_mmio_write(ptr: *mut u8, size: usize, value: u64);
}

/// The physical address of the device's registers, as in `virtio-gpu.toml`.
pub const DEVICE: usize = 0x1000_8000;
pub const RINGS: usize = SRC;
pub const DESC: usize = RINGS;
pub const AVAIL: usize = RINGS + 0x100;
pub const USED: usize = RINGS + 0x200;
pub const QUEUE_SIZE: usize = 4;
pub const CMD: usize = SRC + 0x1000;
pub const RESP: usize = CMD + 0x800;

pub unsafe fn reg_read(offset: usize) -> u32 {
    unsafe { kern_miri_mmio_read(at(LINEAR + DEVICE + offset), 4) as u32 }
}

pub unsafe fn reg_write(offset: usize, value: u32) {
    unsafe { kern_miri_mmio_write(at(LINEAR + DEVICE + offset), 4, value.into()) }
}

/// Physical memory at `paddr` as a pointer to `T`, through `LINEAR`.
pub fn phys<T>(paddr: usize) -> *mut T {
    at(LINEAR + paddr).cast()
}

/// Sets up the paging, the ring and command pages, and the device with the
/// control queue ready, following VIRTIO 1.3, 3.1.1, accepting only
/// `VIRTIO_F_VERSION_1`.
pub unsafe fn init_device() {
    unsafe {
        prepare_paging();
        kern_miri_alloc_pages(RINGS, 2);
        kern_miri_zero(RINGS, 2);

        assert_eq!(reg_read(0x000), 0x7472_6976);
        assert_eq!(reg_read(0x004), 2);
        assert_eq!(reg_read(0x008), 16, "GPU device");
        reg_write(0x070, 0);
        reg_write(0x070, 1 | 2);
        reg_write(0x024, 1);
        reg_write(0x020, 1);
        reg_write(0x024, 0);
        reg_write(0x020, 0);
        reg_write(0x070, 1 | 2 | 8);
        assert_eq!(reg_read(0x070), 1 | 2 | 8, "FEATURES_OK");
        reg_write(0x030, 0);
        reg_write(0x038, QUEUE_SIZE as u32);
        reg_write(0x080, DESC as u32);
        reg_write(0x084, 0);
        reg_write(0x090, AVAIL as u32);
        reg_write(0x094, 0);
        reg_write(0x0a0, USED as u32);
        reg_write(0x0a4, 0);
        reg_write(0x044, 1);
        reg_write(0x070, 1 | 2 | 8 | 4);
    }
}

/// Writes the 32-bit words `words` at `CMD`, sends the first `len` bytes as
/// a command with a response buffer of `resp_len` bytes at `RESP`, and
/// returns the bytes the device wrote. The command's header has type
/// `words[0]` and the fields after it as given.
pub unsafe fn command(words: &[u32], len: usize, resp_len: u32) -> u32 {
    unsafe {
        kern_miri_zero(CMD, 1);
        for (i, word) in words.iter().enumerate() {
            phys::<u32>(CMD + 4 * i).write_volatile(*word);
        }
        phys::<u64>(DESC).write_volatile(CMD as u64);
        phys::<u32>(DESC + 8).write_volatile(len as u32);
        phys::<u16>(DESC + 12).write_volatile(1);
        phys::<u16>(DESC + 14).write_volatile(1);
        phys::<u64>(DESC + 16).write_volatile(RESP as u64);
        phys::<u32>(DESC + 24).write_volatile(resp_len);
        phys::<u16>(DESC + 28).write_volatile(2);
        phys::<u16>(DESC + 30).write_volatile(0);
        let idx = phys::<u16>(AVAIL + 2).read_volatile();
        phys::<u16>(AVAIL + 4 + 2 * (idx as usize % QUEUE_SIZE)).write_volatile(0);
        phys::<u16>(AVAIL + 2).write_volatile(idx.wrapping_add(1));
        reg_write(0x050, 0);
        assert_eq!(phys::<u16>(USED + 2).read_volatile(), idx.wrapping_add(1));
        let elem = USED + 4 + 8 * (idx as usize % QUEUE_SIZE);
        assert_eq!(phys::<u32>(elem).read_volatile(), 0, "head");
        phys::<u32>(elem + 4).read_volatile()
    }
}

/// Word `i` of the response.
pub unsafe fn resp(i: usize) -> u32 {
    unsafe { phys::<u32>(RESP + 4 * i).read_volatile() }
}

/// Sends a command of `words` (all of them) and returns the response type.
pub unsafe fn simple(words: &[u32]) -> u32 {
    unsafe {
        assert_eq!(command(words, 4 * words.len(), 24), 24);
        resp(0)
    }
}

pub const GET_DISPLAY_INFO: u32 = 0x100;
pub const CREATE_2D: u32 = 0x101;
pub const UNREF: u32 = 0x102;
pub const SET_SCANOUT: u32 = 0x103;
pub const FLUSH: u32 = 0x104;
pub const TRANSFER: u32 = 0x105;
pub const ATTACH: u32 = 0x106;
pub const DETACH: u32 = 0x107;
pub const OK: u32 = 0x1100;
pub const UNSPEC: u32 = 0x1200;
pub const SCANOUT_ID: u32 = 0x1202;
pub const RESOURCE_ID: u32 = 0x1203;
pub const PARAMETER: u32 = 0x1205;

/// The six header words of a command of type `ty` without a fence.
pub fn hdr(ty: u32) -> [u32; 6] {
    [ty, 0, 0, 0, 0, 0]
}

pub fn create_2d(id: u32, format: u32, width: u32, height: u32) -> Vec<u32> {
    [&hdr(CREATE_2D)[..], &[id, format, width, height]].concat()
}

pub fn attach(id: u32, addr: usize, len: u32) -> Vec<u32> {
    [&hdr(ATTACH)[..], &[id, 1, addr as u32, (addr >> 32) as u32, len, 0]].concat()
}

pub fn set_scanout(rect: [u32; 4], scanout: u32, id: u32) -> Vec<u32> {
    [&hdr(SET_SCANOUT)[..], &rect, &[scanout, id]].concat()
}

pub fn transfer(rect: [u32; 4], offset: u64, id: u32) -> Vec<u32> {
    [&hdr(TRANSFER)[..], &rect, &[offset as u32, (offset >> 32) as u32, id, 0]].concat()
}

pub fn flush(rect: [u32; 4], id: u32) -> Vec<u32> {
    [&hdr(FLUSH)[..], &rect, &[id, 0]].concat()
}
