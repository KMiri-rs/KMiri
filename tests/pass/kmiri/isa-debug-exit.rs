//@compile-flags: -Zkmiri-toml=dev/test_utils/isa-debug-exit.toml
//! `[isa_debug_exit]` gives the machine QEMU's `isa-debug-exit` device, and
//! `hypervisor = true` in `[cpuid]` makes the CPU report QEMU's TCG as its
//! hypervisor, which is how a kernel finds out that it may use the device
//! (OSTD's `arch/x86/power.rs`).
//!
//! The ports of the device read 0; the ports next to them float. A write ends
//! the run with exit code `(value << 1) | 1`, which is never 0, so this test
//! does not write.

use std::arch::x86_64::__cpuid;

unsafe extern "Rust" {
    fn kern_miri_port_read(port: u16, size: usize) -> u32;
}

fn main() {
    // The hypervisor bit, and the signature in EBX, ECX and EDX.
    assert_ne!(__cpuid(1).ecx & 1 << 31, 0);
    let leaf = __cpuid(0x4000_0000);
    assert_eq!(leaf.eax, 0x4000_0001);
    let signature: Vec<u8> =
        [leaf.ebx, leaf.ecx, leaf.edx].iter().flat_map(|r| r.to_le_bytes()).collect();
    assert_eq!(signature, b"TCGTCGTCGTCG");
    let features = __cpuid(0x4000_0001);
    assert_eq!([features.eax, features.ebx, features.ecx, features.edx], [0; 4]);

    unsafe {
        for port in 0xf4..0xf8 {
            assert_eq!(kern_miri_port_read(port, 1), 0);
        }
        assert_eq!(kern_miri_port_read(0xf4, 4), 0);
        assert_eq!(kern_miri_port_read(0xf3, 1), 0xff);
        assert_eq!(kern_miri_port_read(0xf8, 1), 0xff);
    }
}
