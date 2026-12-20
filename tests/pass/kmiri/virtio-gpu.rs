//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-gpu.toml -Zmiri-permissive-provenance -Zmiri-disable-isolation

//! The virtio GPU that `[[virtio_gpu]]` in the KMiri config adds, as QEMU
//! 11.1's `virtio-gpu-device`:
//!
//! - It offers what QEMU's offers: EDID, indirect descriptors, the event
//!   index, version 1 and queue reset; a control queue of at most 64 entries
//!   and a cursor queue of at most 16; one scanout and no capability sets.
//! - The 2D commands give QEMU's responses, errors included, and a fenced
//!   command's response carries its fence.
//! - A transfer copies the backing into the resource, row by row for part
//!   of the width; the screendump file is then the scanout as QEMU's
//!   `screendump` writes it.

#[path = "../../../dev/test_utils/virtio_gpu.rs"]
mod utils;

use utils::*;

const FB: usize = DST;

fn main() {
    unsafe {
        init_device();
        reg_write(0x014, 0);
        assert_eq!(reg_read(0x010), 0x3000_0002);
        reg_write(0x014, 1);
        assert_eq!(reg_read(0x010), 0x101);
        reg_write(0x030, 1);
        assert_eq!(reg_read(0x034), 1024);
        reg_write(0x030, 0);
        assert_eq!(reg_read(0x034), 1024);
        assert_eq!(reg_read(0x100), 0, "events_read");
        assert_eq!(reg_read(0x108), 1, "num_scanouts");
        assert_eq!(reg_read(0x10c), 0, "num_capsets");
        assert_eq!(reg_read(0x110), 0xffff_ffff);

        // A fenced `GET_DISPLAY_INFO`.
        assert_eq!(command(&[GET_DISPLAY_INFO, 1, 0x1234, 0, 7, 0], 24, 512), 408);
        assert_eq!([resp(0), resp(1), resp(2), resp(3), resp(4)], [0x1101, 1, 0x1234, 0, 7]);
        assert_eq!([resp(6), resp(7), resp(8), resp(9), resp(10)], [0, 0, 1280, 800, 1]);
        assert_eq!(resp(16), 0, "scanout 1 is disabled");
        // A command shorter than its header.
        assert_eq!(command(&[GET_DISPLAY_INFO, 1, 0x1234], 8, 24), 24);
        assert_eq!([resp(0), resp(1), resp(2)], [PARAMETER, 0, 0]);
        assert_eq!(simple(&hdr(0x199)), UNSPEC);

        assert_eq!(simple(&create_2d(0, 1, 16, 16)), RESOURCE_ID);
        assert_eq!(simple(&create_2d(1, 5, 16, 16)), PARAMETER);
        // B8G8R8A8: a pixel is the bytes blue, green, red, alpha.
        assert_eq!(simple(&create_2d(1, 1, 16, 16)), OK);
        assert_eq!(simple(&create_2d(1, 1, 16, 16)), RESOURCE_ID);
        assert_eq!(simple(&set_scanout([0, 0, 16, 16], 0, 1)), UNSPEC, "no backing");
        assert_eq!(simple(&transfer([0, 0, 16, 16], 0, 1)), UNSPEC, "no backing");
        assert_eq!(simple(&attach(2, FB, 1024)), RESOURCE_ID);
        kern_miri_alloc_pages(FB, 1);
        zero_frames(FB, 1);
        hand_over(FB, 0x1000);
        assert_eq!(simple(&attach(1, FB, 1024)), OK);
        assert_eq!(simple(&attach(1, FB, 1024)), UNSPEC, "already attached");
        // Memory that nothing is assigned to goes through a bounce buffer, as
        // when Tock's driver attaches address 1 before it draws.
        assert_eq!(simple(&create_2d(2, 1, 16, 16)), OK);
        assert_eq!(simple(&attach(2, FB, 0)), UNSPEC, "an empty entry");
        assert_eq!(simple(&attach(2, 1, 1)), OK);
        assert_eq!(simple(&transfer([0, 0, 16, 16], 0, 2)), OK);
        assert_eq!(simple(&[&hdr(DETACH)[..], &[2, 0]].concat()), OK);
        assert_eq!(simple(&[&hdr(UNREF)[..], &[2, 0]].concat()), OK);

        assert_eq!(simple(&set_scanout([0, 0, 16, 16], 1, 1)), SCANOUT_ID);
        assert_eq!(simple(&set_scanout([0, 0, 15, 16], 0, 1)), PARAMETER);
        assert_eq!(simple(&set_scanout([1, 0, 16, 16], 0, 1)), PARAMETER);
        assert_eq!(simple(&set_scanout([0, 0, 16, 16], 0, 1)), OK);
        assert_eq!(simple(&flush([0, 0, 16, 16], 1)), OK);
        assert_eq!(simple(&flush([0, 1, 16, 16], 1)), PARAMETER);
        assert_eq!(simple(&transfer([0, 0, 17, 16], 0, 1)), PARAMETER);

        // Every pixel of the backing is blue 1, green 2, red 3; then a
        // transfer of the whole resource.
        for p in 0..256 {
            phys::<u32>(FB + 4 * p).write_volatile(0xff03_0201);
        }
        assert_eq!(simple(&transfer([0, 0, 16, 16], 0, 1)), OK);
        let dump = || std::fs::read("target/kmiri-virtio-gpu-test.ppm").unwrap();
        // A rectangle of part of the width: pixels 4 to 11 of rows 2 and 3,
        // from rows 0 and 1 of the backing (its stride is the resource's), of
        // which row 0 is now red 9.
        for p in 0..16 {
            phys::<u32>(FB + 4 * p).write_volatile(0xff09_0000);
        }
        assert_eq!(simple(&transfer([4, 2, 8, 2], 0, 1)), OK);
        let image = dump();
        let (head, pixels) = image.split_at(13);
        assert_eq!(head, b"P6\n16 16\n255\n");
        assert_eq!(pixels.len(), 16 * 48);
        for row in 0..16 {
            for column in 0..16 {
                let i = 48 * row + 3 * column;
                let red = row == 2 && (4..12).contains(&column);
                let rgb = if red { [9, 0, 0] } else { [3, 2, 1] };
                assert_eq!(pixels[i..i + 3], rgb, "row {row}, column {column}");
            }
        }

        assert_eq!(simple(&[&hdr(DETACH)[..], &[1, 0]].concat()), OK);
        assert_eq!(simple(&[&hdr(DETACH)[..], &[1, 0]].concat()), UNSPEC);
        assert_eq!(simple(&[&hdr(UNREF)[..], &[1, 0]].concat()), OK);
        assert_eq!(simple(&[&hdr(UNREF)[..], &[1, 0]].concat()), RESOURCE_ID);
        assert_eq!(simple(&create_2d(1, 1, 16, 16)), OK, "the id is free again");
    }
}
