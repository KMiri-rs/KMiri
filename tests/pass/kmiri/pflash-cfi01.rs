//@compile-flags: -Zkmiri-toml=dev/test_utils/pflash-cfi01.toml -Zmiri-permissive-provenance

//! A CFI flash as QEMU's `pflash_cfi01`: reads of the array, block erase,
//! single-word program and the status register, as a driver uses them. The
//! array holds the image file when the program starts.

use std::ptr::with_exposed_provenance_mut;

const FLASH: usize = 0x400_0000;
const SECTOR: usize = 0x1_0000;
const IMAGE: &[u8] = b"TBF header bytes";

unsafe fn read(offset: usize) -> u32 {
    unsafe { with_exposed_provenance_mut::<u32>(FLASH + offset).read_volatile() }
}

unsafe fn write(offset: usize, value: u32) {
    unsafe { with_exposed_provenance_mut::<u32>(FLASH + offset).write_volatile(value) }
}

fn main() {
    unsafe {
        // Read-array mode: the array, also through a reference.
        let image: &[u8; 16] = &*with_exposed_provenance_mut::<[u8; 16]>(FLASH);
        assert_eq!(image, IMAGE);
        assert_eq!(read(0), u32::from_le_bytes(*b"TBF "));

        // Block erase of the second sector; until read-array, loads read the
        // status of both devices of the bank.
        write(SECTOR + 0x100, 0x20);
        assert_eq!(read(SECTOR), 0x0080_0080);
        write(SECTOR, 0xff);
        assert_eq!(read(SECTOR), 0xffff_ffff);
        assert_eq!(read(2 * SECTOR - 4), 0xffff_ffff);
        assert_eq!(read(0), u32::from_le_bytes(*b"TBF "), "another sector");

        // Single-word program stores the value as it is.
        write(SECTOR + 8, 0x40);
        write(SECTOR + 8, 0x1234_5678);
        assert_eq!(read(SECTOR + 8) & 0xff, 0x80, "status");
        write(SECTOR + 8, 0xff);
        assert_eq!(read(SECTOR + 8), 0x1234_5678);
        assert_eq!(read(SECTOR + 4), 0xffff_ffff);

        // Status register, clear status.
        write(0, 0x70);
        assert_eq!(read(0), 0x0080_0080);
        write(0, 0x50);
        assert_eq!(read(0), u32::from_le_bytes(*b"TBF "), "0x50 returns to read-array");
        write(0, 0x70);
        assert_eq!(read(0), 0);
        write(0, 0xff);
        assert_eq!(image, IMAGE);
    }
}
