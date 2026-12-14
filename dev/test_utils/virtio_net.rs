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
pub const F_CTRL_RX: u64 = 1 << 18;
pub const F_CTRL_VLAN: u64 = 1 << 19;
pub const F_CTRL_RX_EXTRA: u64 = 1 << 20;
pub const F_CTRL_MAC_ADDR: u64 = 1 << 23;
pub const CONTROLQ: usize = 2;
/// The length of `struct virtio_net_hdr_v1`.
pub const HEADER_LEN: usize = 12;
/// Where the tests put the packet they transmit, and the receive buffers.
pub const SEND: usize = BUFFERS;
pub const RECV: usize = BUFFERS + 0x800;
/// Where `control` puts a command, and its status.
pub const COMMAND: usize = BUFFERS + 0xe00;
pub const STATUS: usize = BUFFERS + 0xff0;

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
    frame_to([0xff; 6], len, seed)
}

/// `frame` to the address `dest`.
pub fn frame_to(dest: [u8; 6], len: usize, seed: u8) -> Vec<u8> {
    let mut frame = dest.to_vec();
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

/// Sends the control command `command` of class `class` with `data`: the
/// header and the data in descriptor 0, chained to the status byte in
/// descriptor 1. Returns the status the device wrote.
pub unsafe fn control(class: u8, command: u8, data: &[u8]) -> u8 {
    unsafe {
        let mut request = vec![class, command];
        request.extend_from_slice(data);
        put(COMMAND, &request);
        put(STATUS, &[0xff]);
        let desc = rings(CONTROLQ);
        phys::<u64>(desc).write_volatile(COMMAND as u64);
        phys::<u32>(desc + 8).write_volatile(request.len() as u32);
        phys::<u16>(desc + 12).write_volatile(1);
        phys::<u16>(desc + 14).write_volatile(1);
        phys::<u64>(desc + 16).write_volatile(STATUS as u64);
        phys::<u32>(desc + 24).write_volatile(1);
        phys::<u16>(desc + 28).write_volatile(2);
        phys::<u16>(desc + 30).write_volatile(0);
        let taken = used_idx(CONTROLQ);
        let avail = rings(CONTROLQ) + 0x100;
        let idx = phys::<u16>(avail + 2).read_volatile();
        phys::<u16>(avail + 4 + 2 * (idx as usize % QUEUE_SIZE)).write_volatile(0);
        phys::<u16>(avail + 2).write_volatile(idx.wrapping_add(1));
        reg_write(0x050, 4, CONTROLQ as u32);
        assert_eq!(
            used_idx(CONTROLQ),
            taken.wrapping_add(1),
            "the device takes the command at once"
        );
        assert_eq!(used(CONTROLQ, taken as usize % QUEUE_SIZE), (0, 1), "the status, one byte");
        get(STATUS, 1)[0]
    }
}
