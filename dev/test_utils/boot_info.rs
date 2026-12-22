//! What KMiri tells a kernel when it starts it (`src/mirch/boot_info.rs`), for tests whose
//! entry is `miri_start`.

#![allow(dead_code)]

/// Of the memory map: `kind` is 1 for RAM that the kernel may use and 2 for reserved.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Memory {
    pub base: usize,
    pub len: usize,
    pub kind: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Device {
    pub base: usize,
    pub len: usize,
    pub line: usize,
}

#[repr(C)]
pub struct BootInfo {
    pub version: usize,
    pub size: usize,
    pub cpus: usize,
    pub flags: usize,
    memory: *const Memory,
    memory_len: usize,
    devices: *const Device,
    devices_len: usize,
    pub cmdline: *const u8,
    pub cmdline_len: usize,
    pub initrd: usize,
    pub initrd_len: usize,
    pub console: *mut u8,
    pub root_page_table: usize,
}

impl BootInfo {
    /// From the arguments of `miri_start`.
    pub fn get(argc: isize, argv: *const *const u8) -> &'static BootInfo {
        let info = unsafe {
            assert!((*argv.offset(argc)).is_null());
            &*(*argv.offset(argc + 1)).cast::<BootInfo>()
        };
        assert_eq!(info.version, 1);
        info
    }

    pub fn memory(&self) -> &'static [Memory] {
        unsafe { std::slice::from_raw_parts(self.memory, self.memory_len) }
    }

    pub fn devices(&self) -> &'static [Device] {
        unsafe { std::slice::from_raw_parts(self.devices, self.devices_len) }
    }

    /// Shows `bytes` on the console.
    pub fn print(&self, bytes: &[u8]) {
        for &byte in bytes {
            unsafe { self.console.write_volatile(byte) };
        }
    }

    /// The command line with its NUL.
    pub fn cmdline(&self) -> Option<&'static [u8]> {
        (!self.cmdline.is_null())
            .then(|| unsafe { std::slice::from_raw_parts(self.cmdline, self.cmdline_len + 1) })
    }
}
