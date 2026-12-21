//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-rng-no-paging.toml -Zmiri-permissive-provenance

//! On a machine without page tables, the address a driver gives the device is
//! physical memory as it is: here the device fills a static buffer whose
//! address the driver puts in a descriptor, with rings in statics too. The
//! registers are reached by volatile accesses at their physical address.

use std::ptr::{addr_of, addr_of_mut, with_exposed_provenance_mut};

unsafe extern "Rust" {
    fn kern_miri_dma_map(daddr: usize, ptr: *mut u8, len: usize, direction: usize);
}

const DEVICE: usize = 0x1000_8000;
const QUEUE_SIZE: usize = 4;
const VIRTQ_DESC_F_WRITE: u16 = 2;
const VIRTQ_AVAIL_F_NO_INTERRUPT: u16 = 1;

#[repr(C, align(16))]
struct Descriptors([Descriptor; QUEUE_SIZE]);

#[repr(C)]
struct Descriptor {
    addr: u64,
    len: u32,
    flags: u16,
    next: u16,
}

#[repr(C, align(2))]
struct Avail {
    flags: u16,
    idx: u16,
    ring: [u16; QUEUE_SIZE],
}

#[repr(C, align(4))]
struct Used {
    flags: u16,
    idx: u16,
    ring: [[u32; 2]; QUEUE_SIZE],
}

const EMPTY: Descriptor = Descriptor { addr: 0, len: 0, flags: 0, next: 0 };
static mut DESC: Descriptors = Descriptors([EMPTY; QUEUE_SIZE]);
static mut AVAIL: Avail =
    Avail { flags: VIRTQ_AVAIL_F_NO_INTERRUPT, idx: 0, ring: [0; QUEUE_SIZE] };
static mut USED: Used = Used { flags: 0, idx: 0, ring: [[0; 2]; QUEUE_SIZE] };
static mut BUF: [u8; 16] = [0; 16];

unsafe fn reg_read(offset: usize) -> u32 {
    unsafe { with_exposed_provenance_mut::<u32>(DEVICE + offset).read_volatile() }
}

unsafe fn reg_write(offset: usize, value: u32) {
    unsafe { with_exposed_provenance_mut::<u32>(DEVICE + offset).write_volatile(value) }
}

fn main() {
    unsafe {
        let desc = addr_of_mut!(DESC).expose_provenance();
        let avail = addr_of_mut!(AVAIL).expose_provenance();
        let used = addr_of_mut!(USED).expose_provenance();
        let buf = addr_of_mut!(BUF).expose_provenance();
        // Handed to the device: the rings it reads, and what it writes.
        kern_miri_dma_map(desc, addr_of_mut!(DESC).cast(), size_of::<Descriptors>(), 0);
        kern_miri_dma_map(avail, addr_of_mut!(AVAIL).cast(), size_of::<Avail>(), 0);
        kern_miri_dma_map(used, addr_of_mut!(USED).cast(), size_of::<Used>(), 1);
        kern_miri_dma_map(buf, addr_of_mut!(BUF).cast(), 16, 1);

        // VIRTIO 1.3, 3.1.1, accepting only `VIRTIO_F_VERSION_1`.
        assert_eq!(reg_read(0x000), 0x7472_6976);
        assert_eq!(reg_read(0x008), 4, "entropy device");
        reg_write(0x070, 0);
        reg_write(0x070, 1 | 2);
        reg_write(0x024, 1);
        reg_write(0x020, 1);
        reg_write(0x070, 1 | 2 | 8);
        reg_write(0x030, 0);
        reg_write(0x038, QUEUE_SIZE as u32);
        reg_write(0x080, desc as u32);
        reg_write(0x084, 0);
        reg_write(0x090, avail as u32);
        reg_write(0x094, 0);
        reg_write(0x0a0, used as u32);
        reg_write(0x0a4, 0);
        reg_write(0x044, 1);
        reg_write(0x070, 1 | 2 | 8 | 4);

        DESC.0[0] = Descriptor { addr: buf as u64, len: 16, flags: VIRTQ_DESC_F_WRITE, next: 0 };
        AVAIL.ring[0] = 0;
        AVAIL.idx = 1;
        reg_write(0x050, 0);

        assert_eq!(addr_of!(USED.idx).read_volatile(), 1);
        assert_eq!(addr_of!(USED.ring[0]).read_volatile(), [0, 16]);
        assert_ne!(addr_of!(BUF).read(), [0; 16], "filled by the device");
        assert_eq!(reg_read(0x060), 0, "no interrupt asked for");
    }
}
