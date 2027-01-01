//! Mirch is the core component of the KernMiri. This module mainly provides abstractions for
//! pseudo physical memory which can be used to simulate the behaviors in physical memory of a system.

mod boot_info;
mod bus;
mod clock;
mod config;
mod config_toml;
mod console_output;
mod cpuid;
mod dma;
mod guest;
mod irq;
mod irq_points;
mod page_table;
mod rvmm_log;
mod tlb;
mod physical_mem;
mod raw_clocks;
mod virtio;
mod virtio_blk;
mod virtio_console;
mod virtio_gpu;
mod virtio_input;
mod virtio_mmio;
mod virtio_mmio_empty;
mod virtio_net;
mod virtio_rng;

pub use self::boot_info::boot_info;
pub use self::bus::*;
pub use self::clock::Clock;
pub use self::config::*;
pub use self::config_toml::*;
pub use self::console_output::console_shows;
pub use self::cpuid::{TARGET_FEATURES, cpuid};
pub use self::dma::{
    DmaAccess, DmaMappings, Freed, check_freed, check_freed_at, dma_map, dma_unmap, handed_over,
    volatile_handed_over,
};
pub use self::irq::*;
pub use self::irq_points::*;
pub use self::page_table::*;
pub use self::physical_mem::*;
pub use self::raw_clocks::*;
pub use self::tlb::*;
pub use self::virtio_blk::*;
pub use self::virtio_console::*;
pub use self::virtio_gpu::*;
pub use self::virtio_input::*;
pub use self::virtio_mmio::*;
pub use self::virtio_mmio_empty::*;
pub use self::virtio_net::*;
pub use self::virtio_rng::*;
