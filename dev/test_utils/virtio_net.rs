//! Shared fixture for the `virtio-net` tests: the minimal driver of the
//! `virtio_console` fixture, for the network device of `virtio-net.toml`.
//! Queue 0 receives and queue 1 transmits; queue 2 is the control queue.

#![allow(dead_code)]

#[path = "virtio_console.rs"]
mod driver;

pub use driver::*;

pub const F_MAC: u64 = 1 << 5;
pub const F_MRG_RXBUF: u64 = 1 << 15;
pub const F_STATUS: u64 = 1 << 16;
pub const F_CTRL_VQ: u64 = 1 << 17;
pub const CONTROLQ: usize = 2;
/// The length of `struct virtio_net_hdr_v1`.
pub const HEADER_LEN: usize = 12;
/// Where the tests put the packet they transmit, and the receive buffers.
pub const SEND: usize = BUFFERS;
pub const RECV: usize = BUFFERS + 0x800;

/// `init_device_queues` for the network device.
pub unsafe fn init_net(features: u64, queues: &[usize]) {
    unsafe { init_queues(1, features, queues) }
}

/// `reset_queues` for the network device.
pub unsafe fn reset_net(features: u64, queues: &[usize]) {
    unsafe { reset_queues(1, features, queues) }
}

/// An Ethernet frame of `len` bytes from the device's address to the
/// broadcast address, with payload bytes counting up from `seed`.
pub fn frame(len: usize, seed: u8) -> Vec<u8> {
    let mut frame = vec![0xff; 6];
    frame.extend_from_slice(&[0x52, 0x54, 0x00, 0x12, 0x34, 0x56]);
    frame.extend_from_slice(&[0x88, 0xb5]);
    frame.extend((frame.len()..len).map(|i| seed.wrapping_add(i as u8)));
    frame
}

/// Transmits `frame` as descriptor `index`, behind a header with `flags`.
pub unsafe fn transmit(index: usize, flags: u8, frame: &[u8]) {
    unsafe {
        let mut packet = vec![0u8; HEADER_LEN];
        packet[0] = flags;
        packet.extend_from_slice(frame);
        put(SEND, &packet);
        offer(TRANSMITQ, index, SEND, packet.len() as u32, false, TRANSMITQ);
    }
}
