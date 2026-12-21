//! The machine's virtual time, in nanoseconds since it started
//! (`kern_miri_time_now`): the timers of the CPUs (`irq.rs`) and the devices
//! (`Device::next_event`) go by it.
//!
//! It advances by `nanos_per_basic_block` of `[clock]` with every basic block
//! that any CPU executes. When every CPU waits for an interrupt, it jumps to
//! the earliest event that can wake one (`concurrency/scheduler.rs`): the
//! deadline of a timer, or the next time a device changes by itself. When the
//! config makes a timer expire early (`tick_irq_knobs`, `irq_points.rs`), it
//! jumps to the timer's deadline. Real time plays no part, so a run is
//! reproducible.

use serde::Deserialize;

/// `[clock]` in the KMiri config.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ClockConfigToml {
    nanos_per_basic_block: u64,
}

impl Default for ClockConfigToml {
    fn default() -> Self {
        Self { nanos_per_basic_block: 1 }
    }
}

impl ClockConfigToml {
    pub fn nanos_per_basic_block(&self) -> u64 {
        self.nanos_per_basic_block
    }
}

pub struct Clock {
    nanos_per_basic_block: u64,
    /// The time minus the time that basic blocks account for.
    offset: u64,
}

impl Clock {
    pub fn new(nanos_per_basic_block: u64) -> Self {
        Self { nanos_per_basic_block, offset: 0 }
    }

    /// The time after `basic_block_count` basic blocks.
    pub fn now(&self, basic_block_count: u64) -> u64 {
        self.offset.wrapping_add(basic_block_count.wrapping_mul(self.nanos_per_basic_block))
    }

    /// Moves the time on to `time`.
    pub fn set(&mut self, time: u64, basic_block_count: u64) {
        self.offset = time.wrapping_sub(basic_block_count.wrapping_mul(self.nanos_per_basic_block));
    }

    /// How many basic blocks take `nanos` nanoseconds.
    pub fn basic_blocks_in(&self, nanos: u64) -> u64 {
        nanos / self.nanos_per_basic_block
    }
}
