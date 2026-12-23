//! What the kernel is told when it starts, as a boot loader or the firmware tells it:
//! the machine's facts that do not change while it runs.
//!
//! The kernel's entry is `miri_start(argc, argv)`. As in the start-up memory of an ELF
//! program, `argv` ends with a null pointer, and what the system tells the program
//! follows it: `argv[argc + 1]` points to the boot information. It is a structure of
//! words of the target (`usize`), and stays valid and unchanged for good:
//!
//! | Word | |
//! |---|---|
//! | 0 | `VERSION`: another number means another layout |
//! | 1 | the length in bytes of all of it, with what the pointers below point to |
//! | 2 | the number of CPUs; CPU 0 is running |
//! | 3 | flags: bit 0, the devices see memory through address translation (`dma.rs`) |
//! | 4, 5 | the memory map: a pointer to its entries, and their number |
//! | 6, 7 | the devices: a pointer to their entries, and their number |
//! | 8, 9 | the command line: a pointer to it, null without one, and its length; a NUL byte follows it, which the length does not count |
//! | 10, 11 | the initial RAM disk: its physical address, 0 without one, and its length |
//! | 12 | a pointer to the transmit register of the console |
//! | 13 | the physical address of the root of the page table that CPU 0 starts with, 0 without one |
//!
//! A kernel sets the root of a CPU with `kern_miri_set_root_page_table` and keeps for itself which
//! one it set. A CPU that `kern_miri_start_cpu` starts has the root of the CPU that started it.
//!
//! An entry of the memory map is three words: the physical address, the length and the
//! kind (1 RAM that the kernel may use, 2 reserved). Omitted ranges are no RAM. An entry
//! of a device is three words: the physical address and the length of its registers, which
//! are laid out as virtio over MMIO specifies, and its interrupt line.
//!
//! The register of the console is the data register of a UART that is always ready: each byte
//! that the kernel stores there with a volatile access is shown on the console, which is
//! standard output. It is no memory: a plain access is an error, as on any device. The pointer
//! stays valid like the rest, whatever the kernel maps, so that a kernel can print from its
//! first step to its last.
//!
//! KMiri keeps it where it keeps `argv`: in memory of its own, which the memory map does not
//! give to the kernel. So a machine needs no reserved memory for it, and the kernel can
//! read it before it set up any mapping and after. The initial RAM disk can be large and
//! lies in the reserved memory of the memory map, page-aligned, as a boot loader puts it.

use rustc_abi::{Align, Size};
use rustc_middle::mir::interpret::AllocInit;

use crate::*;

/// The version of the layout above.
pub const VERSION: u64 = 1;
const HEADER_WORDS: u64 = 14;
const ENTRY_WORDS: u64 = 3;

/// Makes the boot information and returns the pointer to it.
pub fn boot_info<'tcx>(ecx: &mut MiriInterpCx<'tcx>) -> InterpResult<'tcx, Pointer> {
    let map: Vec<[u64; 3]> =
        mirch::memory_map().iter().map(|e| [e.base, e.len, e.kind.as_u32().into()]).collect();
    let devices: Vec<[u64; 3]> = ecx
        .machine
        .devices
        .iter()
        .map(|device| {
            let device = device.as_ref().unwrap();
            let (base, len) = device.window();
            [base, len, device.irq_line().into()]
        })
        .collect();
    let cmdline =
        ecx.machine.kmiri_toml.as_ref().and_then(|toml| toml.cmdline()).map(str::to_owned);
    if cmdline.as_ref().is_some_and(|line| line.contains('\0')) {
        throw_unsup_format!("the `cmdline` of the KMiri config contains a NUL byte");
    }
    let (initrd, initrd_len) = ecx.initrd()?;

    let word = ecx.pointer_size();
    let entries = u64::try_from(map.len() + devices.len()).unwrap();
    let text = word * (HEADER_WORDS + ENTRY_WORDS * entries);
    let text_len = cmdline.as_ref().map_or(0, |line| u64::try_from(line.len()).unwrap());
    let size = text + Size::from_bytes(cmdline.as_ref().map_or(0, |_| text_len + 1));
    let align = Align::from_bytes(word.bytes()).unwrap();
    let kind = MiriMemoryKind::Machine.into();
    let info: Pointer = ecx.allocate_ptr(size, align, kind, AllocInit::Zero)?.into();

    let mut at = 0;
    let usize_layout = ecx.machine.layouts.usize;
    let pointer_layout = ecx.machine.layouts.unit_ptr_const;
    let mut put = |ecx: &mut MiriInterpCx<'tcx>, value: Scalar| -> InterpResult<'tcx> {
        let layout = if matches!(value, Scalar::Ptr(..)) { pointer_layout } else { usize_layout };
        let place = ecx.ptr_to_mplace(info.wrapping_offset(word * at, ecx), layout);
        at += 1;
        ecx.write_scalar(value, &place)
    };
    let int = |ecx: &MiriInterpCx<'tcx>, value: u64| Scalar::from_target_usize(value, ecx);
    let pointer = |ecx: &MiriInterpCx<'tcx>, offset: Size| {
        Scalar::from_maybe_pointer(info.wrapping_offset(offset, ecx), ecx)
    };
    let map_at = word * HEADER_WORDS;
    let devices_at = map_at + word * (ENTRY_WORDS * u64::try_from(map.len()).unwrap());
    let flags = u64::from(ecx.machine.dma_mappings.translation);
    let cpus = u64::try_from(ecx.machine.threads.num_cpus()).unwrap();
    for value in [VERSION, size.bytes(), cpus, flags] {
        put(ecx, int(ecx, value))?;
    }
    put(ecx, pointer(ecx, map_at))?;
    put(ecx, int(ecx, u64::try_from(map.len()).unwrap()))?;
    put(ecx, pointer(ecx, devices_at))?;
    put(ecx, int(ecx, u64::try_from(devices.len()).unwrap()))?;
    let line = if cmdline.is_some() { pointer(ecx, text) } else { int(ecx, 0) };
    put(ecx, line)?;
    for value in [text_len, initrd, initrd_len] {
        put(ecx, int(ecx, value))?;
    }
    let register: Pointer =
        ecx.allocate_ptr(Size::from_bytes(1), Align::ONE, kind, AllocInit::Zero)?.into();
    let (register_id, ..) = ecx.ptr_get_alloc_id(register, 0)?;
    ecx.machine.console = Some((register_id, register.addr().bytes()));
    ecx.machine.alloc_addresses.borrow_mut().device_allocs.insert(register_id);
    put(ecx, Scalar::from_maybe_pointer(register, ecx))?;
    let root = if ecx.machine.is_page_table_enabled() { mirch::BOOT_PT_PADDR as u64 } else { 0 };
    put(ecx, int(ecx, root))?;
    for value in map.iter().chain(&devices).flatten() {
        put(ecx, int(ecx, *value))?;
    }
    if let Some(line) = cmdline {
        ecx.write_bytes_ptr(info.wrapping_offset(text, ecx), line.bytes().chain([0]))?;
    }
    let (alloc_id, ..) = ecx.ptr_get_alloc_id(info, 0)?;
    ecx.get_alloc_raw_mut(alloc_id)?.0.mutability = rustc_ast::Mutability::Not;
    interp_ok(info)
}
