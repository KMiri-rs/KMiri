//! The machine's virtual time, in ticks: devices count their delays in it
//! (`Device::next_event`), and the CLINT (`clint.rs`) shows it as `mtime`.
//!
//! It advances by one every `basic_blocks_per_tick` basic blocks that any CPU
//! executes. When every CPU waits for an interrupt, it jumps to the earliest
//! event that can wake one (`concurrency/scheduler.rs`): a CLINT timer
//! compare value, the next periodic tick of `[irq]`, or the next time a device
//! changes by itself. A store to the CLINT's `mtime` sets it.
//!
//! The rate is `basic_blocks_per_tick` of `[clint]` if the KMiri config has
//! one, as the CLINT's `mtime` was the machine's only time before; without a
//! CLINT (x86) it is one tick per basic block. Real time plays no part, so a
//! run is reproducible.

pub struct Clock {
    basic_blocks_per_tick: u64,
    /// The time minus the time that basic blocks account for.
    offset: u64,
}

impl Clock {
    pub fn new(basic_blocks_per_tick: u64) -> Self {
        Self { basic_blocks_per_tick, offset: 0 }
    }

    /// The time after `basic_block_count` basic blocks.
    pub fn now(&self, basic_block_count: u64) -> u64 {
        self.offset.wrapping_add(basic_block_count / self.basic_blocks_per_tick)
    }

    /// Sets the time to `time` (a store to `mtime`, or a jump forward).
    pub fn set(&mut self, time: u64, basic_block_count: u64) {
        self.offset = time.wrapping_sub(basic_block_count / self.basic_blocks_per_tick);
    }
}
