//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-no-paging.toml -Zmiri-permissive-provenance

//! The user program as a script on a machine without a page table (a
//! microcontroller with a memory protection unit, as Tock runs on). KMiri
//! cannot tell which accesses user mode may make there: for each access of
//! the script it asks the port layer (event 3), which decides as the
//! machine's protection unit would, and calls again with 1 in `why` to
//! allow it, or 0. It asks again for a denied access.
//!
//! The kernel returns four values. The script names them after its step
//! (`$r`, `$r.1`..`$r.3`), and the values the program starts with
//! `$start`..`$start.3`.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

/// The program's memory (in the `AppMem` pool), and how much of it user mode
/// may access.
const M: usize = 0x200_0000;
const LEN: usize = 0x1000;

fn main() {
    // The start values: flash, memory, its size, the break.
    let mut pos =
        UserPosition { values: [0x8010_0000, M, LEN, M + LEN], ..UserPosition::default() };
    let mut why = UserEntry::default();
    let mut accesses = Vec::new();
    let mut calls = Vec::new();
    let mut denied_once = false;
    loop {
        match user_step(0, &mut pos, &mut why) {
            SYSCALL => {
                let [nr, a0, a1, a2, a3, ..] = why.words;
                calls.push((nr, [a0, a1, a2, a3]));
                pos.values = match nr {
                    // Reads the bytes the program wrote; four results.
                    4 => {
                        let mut bytes = vec![0u8; a1];
                        unsafe { kern_miri_copy(bytes.as_mut_ptr(), at(a0), a1, std::ptr::null_mut()) };
                        assert_eq!(bytes, b"hi");
                        // The last one above `i64::MAX`.
                        [128, 7, 8, 0x8000_0000_0000_0009]
                    }
                    5 => [0; 4],
                    6 => break,
                    nr => panic!("system call {nr}"),
                };
            }
            ACCESS => {
                let [addr, len, write, ..] = why.words;
                accesses.push((addr - M, len, write));
                // The protection unit lets user mode access its memory only,
                // until the kernel grows it.
                let allowed = addr + len <= M + LEN || denied_once;
                denied_once |= !allowed;
                why.words[3] = allowed as usize;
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
