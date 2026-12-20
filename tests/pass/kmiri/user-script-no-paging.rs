//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-no-paging.toml -Zmiri-permissive-provenance

//! The user program as a script on a machine without a page table (a
//! microcontroller with a memory protection unit, as Tock runs on). KMiri
//! cannot tell which accesses user mode may make there: for each access of
//! the script it asks the port layer (event 3), which decides as the
//! machine's protection unit would, and calls again with 1 to allow it. A
//! denied access faults; the next call retries it.
//!
//! The kernel returns in four registers: `prev_ret` and, on the way in,
//! `out[0..3]`. The script names them after its step (`$r`, `$r.1`..`$r.3`),
//! and the registers the program starts with `$start`..`$start.3`.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

unsafe extern "Rust" {
    fn kern_miri_user_script() -> bool;
    fn kern_miri_user_step(
        ctx: usize,
        pc: *mut usize,
        prev_ret: usize,
        out: *mut [usize; 7],
    ) -> usize;
}

/// The program counter of the user context, where KMiri keeps the program's place in its steps.
static mut PC: usize = 0;

/// The program's memory (in the `AppMem` pool), and how much of it user mode
/// may access.
const M: usize = 0x200_0000;
const LEN: usize = 0x1000;

fn main() {
    assert!(unsafe { kern_miri_user_script() });

    // The start registers: flash, memory, its size, the break.
    let mut ret = 0x8010_0000;
    let mut more = [M, LEN, M + LEN];
    let mut accesses = Vec::new();
    let mut calls = Vec::new();
    let mut denied_once = false;
    loop {
        let mut out = [more[0], more[1], more[2], 0, 0, 0, 0];
        match unsafe { kern_miri_user_step(0, &raw mut PC, ret, &mut out) } {
            0 => {
                // Past the `ecall`, as a RISC-V kernel moves the program counter.
                unsafe { PC += 4 };
                let [nr, a0, a1, a2, a3, ..] = out;
                calls.push((nr, [a0, a1, a2, a3]));
                (ret, more) = match nr {
                    // Reads the bytes the program wrote; four results.
                    4 => {
                        let mut bytes = vec![0u8; a1];
                        unsafe { kern_miri_copy(bytes.as_mut_ptr(), at(a0), a1, std::ptr::null_mut()) };
                        assert_eq!(bytes, b"hi");
                        // The last one above `i64::MAX`.
                        (128, [7, 8, 0x8000_0000_0000_0009])
                    }
                    5 => (0, [0; 3]),
                    6 => break,
                    _ => panic!("system call {nr}"),
                };
            }
            3 => {
                let [addr, len, write, ..] = out;
                accesses.push((addr - M, len, write));
                // The protection unit lets user mode access its memory only,
                // until the kernel grows it.
                let allowed = addr + len <= M + LEN || denied_once;
                denied_once |= !allowed;
                ret = allowed as usize;
                more = [0; 3];
            }
            event => panic!("event {event}"),
        }
    }
    assert_eq!(
        calls,
        [(4, [M, 2, 0, 0]), (5, [7, 8, 0x8000_0000_0000_0009, LEN]), (6, [0, 0, 0, 0])]
    );
    assert_eq!(
        accesses,
        [(0, 2, 1), (0x1000, 1, 1), (0x1000, 1, 1), (0, 2, 0)],
        "the denied write is asked for again"
    );
}
