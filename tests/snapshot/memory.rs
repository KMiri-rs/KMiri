//! What a branch writes to the simulated physical memory is its own, also
//! where the machine maps the frames a second time: here a block of the
//! kernel lies over frames that do not follow each other. An interrupt handler
//! writes through the block, and the kernel reads through the linear mapping.
//! Later the kernel maps the frames in another order.
//! The branches run at the same time and differ in when the interrupt comes.

#[path = "../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../dev/test_utils/vmap.rs"]
mod vmap;

use std::sync::atomic::{AtomicU64, Ordering};

use vmap::*;

static ROUND: AtomicU64 = AtomicU64::new(0);

fn entry(_kind: u32, _line: u32) {
    irq::next_tick();
    let round = ROUND.load(Ordering::Relaxed);
    for page in 0..3 {
        unsafe { utils::at(VM + page * 0x1000 + 8).cast::<u64>().write(round) };
    }
}

#[inline(never)]
fn booted() {}

#[inline(never)]
fn round(i: u64) {
    ROUND.store(i, Ordering::Relaxed);
}

fn main() {
    irq::register_entry(entry);
    irq::start_timer();
    unsafe {
        frames();
        let mut heap = block(0x3000).cast::<u64>();
        for i in 0..0x600 {
            heap.add(i).write(1);
        }
        booted();
        let mut sum = 0;
        for i in 1..=30 {
            round(i);
            if i == 15 {
                kern_miri_pool_died(heap.cast(), 0x3000);
                for page in 0..3 {
                    unmap(page);
                    map(page, FRAMES[2 - page]);
                }
                heap = block(0x3000).cast();
            }
            heap.add(0x200 + i as usize).write(i);
            for page in 0..3 {
                sum += linear(page, 8).cast::<u64>().read();
                sum += linear(page, 8 * i as usize).cast::<u64>().read();
            }
        }
        println!("sum={sum}");
        println!("last={}", heap.add(1).read());
    }
}
