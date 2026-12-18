//! The machine's virtual time, in ticks: devices count their delays in it
//! (`Device::next_event`), and the CLINT (`clint.rs`) shows it as `mtime`.
//!
//! It advances by one every `basic_blocks_per_tick` basic blocks that any CPU
//! executes. When every CPU waits for an interrupt, it jumps to the earliest
//! event that can wake one (`concurrency/scheduler.rs`): a CLINT timer
//! compare value, the next periodic tick of `[irq]`, or the next time a device
//! changes by itself. When an injection counter of `[irq]` makes the local
//! timer of a CPU expire early, it jumps to when that timer expires
//! (`MiriMachine::local_timer`). A store to the CLINT's `mtime` sets it.
//!
//! The rate is `basic_blocks_per_tick` of `[clint]` if the KMiri config has
//! one, as the CLINT's `mtime` was the machine's only time before; without a
//! CLINT (x86) it is one tick per basic block. Real time plays no part, so a
//! run is reproducible.
//!
//! What a tick stands for is the machine's: with a CLINT it is a tick of
//! `mtime`, `timebase_frequency` of `[clint]` of them a second (10 MHz on
//! QEMU's `virt`); on x86 the device models take it as a nanosecond. A span
//! of real time that the KMiri config gives, such as a `run` step of the user
//! script, goes by it (`ticks_from_nanos`).

pub struct Clock {
    basic_blocks_per_tick: u64,
    /// Ticks per second of the machine's time.
    ticks_per_second: u64,
    /// The time minus the time that basic blocks account for.
    offset: u64,
}

impl Clock {
    pub fn new(basic_blocks_per_tick: u64, ticks_per_second: u64) -> Self {
        Self { basic_blocks_per_tick, ticks_per_second, offset: 0 }
    }

    /// The ticks in `nanos` nanoseconds, rounded down.
    pub fn ticks_from_nanos(&self, nanos: u64) -> u64 {
        let ticks = u128::from(nanos) * u128::from(self.ticks_per_second) / 1_000_000_000;
        u64::try_from(ticks).unwrap_or(u64::MAX)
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
