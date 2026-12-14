//! A virtio network device (VIRTIO 1.3, section 5.1), behind either
//! transport: `[[virtio_net]]` puts one on the virtio MMIO transport
//! (`virtio_mmio.rs`), `[[virtio_net_pci]]` on virtio-pci (`virtio_pci.rs`).
//!
//! rust-vmm has no network device to build on (only the queues, in
//! `virtio-queue`, and the definitions of the packet header and the feature
//! bits, in `virtio-bindings`, both used here). What the device does with a
//! packet is written here, after QEMU's `virtio-net` (`hw/net/virtio-net.c`,
//! QEMU 10.1) with a network backend that has no virtio-net header, such as
//! `-netdev user`:
//!
//! - Features: `VIRTIO_NET_F_MAC`, `MRG_RXBUF`, `STATUS`, `CTRL_VQ`, `CTRL_RX`,
//!   `CTRL_VLAN`, `CTRL_RX_EXTRA`, `CTRL_MAC_ADDR`, `GUEST_ANNOUNCE` and
//!   `CTRL_GUEST_OFFLOADS` (QEMU's defaults; the checksum and segmentation
//!   offloads need a backend with the header, and the legacy `GSO` bit is
//!   not shown by a transport of virtio 1.0, the only kind KMiri has), with
//!   the ring features of the other devices, as QEMU's device shows them
//!   (`dev/qemu-reference/pci-virtio-net`). Modelled: `MAC`, `STATUS` and
//!   `MRG_RXBUF`. A driver that accepts another one, the control queue among
//!   them, is reported (`VirtioDevice::modelled_features`).
//! - Queues: receive (256 entries), transmit (256), control (64).
//! - Configuration: the 6 bytes of the MAC address (`mac` of the config
//!   entry, QEMU's default `52:54:00:12:34:56`), then `status`, which is
//!   `VIRTIO_NET_S_LINK_UP`. The fields after it belong to features the device
//!   does not offer and read as all ones, as in QEMU.
//! - A packet: a header, then the Ethernet frame. The header is
//!   `struct virtio_net_hdr_v1` (12 bytes) if the driver accepted
//!   `VIRTIO_F_VERSION_1` or `MRG_RXBUF`; else it is the legacy
//!   `struct virtio_net_hdr` (10 bytes), which has no `num_buffers`, as on
//!   QEMU. Without the offload features the header of a transmitted packet
//!   must have no flags and no GSO type; anything else is reported. The
//!   header of a received packet is zero but for `num_buffers`, which is 1: a
//!   frame that does not fit in the buffers of one descriptor chain is
//!   reported rather than spread over several, as `MRG_RXBUF` would allow.
//! - The network: `peer = "loopback"` (the default) is a wire back to the
//!   device, so every frame the driver transmits is received again; the
//!   device starts in promiscuous mode, as QEMU's does, and without the
//!   control queue it stays so. `peer = "none"` drops the frames, as an
//!   unconnected port does. Frames wait in the device until the driver has
//!   made receive buffers available; the device then uses them without
//!   another notification.

use std::collections::VecDeque;

use serde::Deserialize;
use virtio_bindings::virtio_net::{
    VIRTIO_NET_F_CTRL_GUEST_OFFLOADS, VIRTIO_NET_F_CTRL_MAC_ADDR, VIRTIO_NET_F_CTRL_RX,
    VIRTIO_NET_F_CTRL_RX_EXTRA, VIRTIO_NET_F_CTRL_VLAN, VIRTIO_NET_F_CTRL_VQ,
    VIRTIO_NET_F_GUEST_ANNOUNCE, VIRTIO_NET_F_MAC, VIRTIO_NET_F_MRG_RXBUF, VIRTIO_NET_F_STATUS,
    VIRTIO_NET_HDR_GSO_NONE, VIRTIO_NET_S_LINK_UP, virtio_net_hdr_v1,
};

use super::guest::{guest_read, guest_write};
use super::virtio::{F_EVENT_IDX, F_INDIRECT_DESC, F_RING_RESET, F_VERSION_1, Queue, VirtioDevice};
use crate::*;

const DEVICE_ID_NET: u32 = 1;
const RECEIVEQ: usize = 0;
const TRANSMITQ: usize = 1;
/// The offset of `num_buffers` in `struct virtio_net_hdr_v1`, its last field:
/// the length of the legacy header, which ends before it.
const NUM_BUFFERS: usize = size_of::<virtio_net_hdr_v1>() - 2;

/// The length of the header of a packet for a driver that accepted
/// `features` (QEMU's `virtio_net_set_mrg_rx_bufs`).
fn header_len(features: u64) -> usize {
    if features & (F_VERSION_1 | 1 << VIRTIO_NET_F_MRG_RXBUF) != 0 {
        size_of::<virtio_net_hdr_v1>()
    } else {
        NUM_BUFFERS
    }
}
/// The size of the configuration space with `MAC` and `STATUS`: `mac`, `status`.
const CONFIG_LEN: usize = 8;

/// What the device is connected to.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum VirtioNetPeer {
    /// A wire back to the device: what it transmits, it receives.
    #[default]
    Loopback,
    /// Nothing: what it transmits is dropped.
    None,
}

/// `[[virtio_net]]` in the KMiri config.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VirtioNetConfigToml {
    /// The physical address of the register window, outside RAM.
    pub base_addr: u64,
    /// The interrupt line of the transport (`virtio_mmio.rs`), if connected.
    #[serde(default)]
    pub irq: Option<u32>,
    /// The MAC address, as `52:54:00:12:34:56` (the default, QEMU's).
    #[serde(default = "default_mac")]
    pub mac: String,
    #[serde(default)]
    pub peer: VirtioNetPeer,
}

pub fn default_mac() -> String {
    "52:54:00:12:34:56".to_string()
}

/// The six bytes of a MAC address written as `52:54:00:12:34:56`.
pub fn parse_mac(mac: &str) -> Option<[u8; 6]> {
    let bytes: Vec<u8> =
        mac.split(':').map(|byte| u8::from_str_radix(byte, 16).ok()).collect::<Option<_>>()?;
    bytes.try_into().ok()
}

pub struct VirtioNet {
    mac: [u8; 6],
    peer: VirtioNetPeer,
    /// The frames that arrived and wait for receive buffers.
    arrived: VecDeque<Vec<u8>>,
    /// Frames arrived and the receive queue has not been looked at since.
    receive_pending: bool,
}

impl VirtioNet {
    /// A device with the MAC address `mac`, which the config check has parsed.
    pub fn new(mac: &str, peer: VirtioNetPeer) -> Self {
        let mac = parse_mac(mac).expect("the config check parses the MAC address");
        VirtioNet { mac, peer, arrived: VecDeque::new(), receive_pending: false }
    }

    /// The driver transmitted `frame`.
    fn transmit(&mut self, frame: Vec<u8>) {
        match self.peer {
            VirtioNetPeer::Loopback => {
                self.arrived.push_back(frame);
                self.receive_pending = true;
            }
            VirtioNetPeer::None => {}
        }
    }
}

impl VirtioDevice for VirtioNet {
    fn device_id(&self) -> u32 {
        DEVICE_ID_NET
    }

    fn features(&self) -> u64 {
        let net = [
            VIRTIO_NET_F_MAC,
            VIRTIO_NET_F_MRG_RXBUF,
            VIRTIO_NET_F_STATUS,
            VIRTIO_NET_F_CTRL_VQ,
            VIRTIO_NET_F_CTRL_RX,
            VIRTIO_NET_F_CTRL_VLAN,
            VIRTIO_NET_F_CTRL_RX_EXTRA,
            VIRTIO_NET_F_GUEST_ANNOUNCE,
            VIRTIO_NET_F_CTRL_MAC_ADDR,
            VIRTIO_NET_F_CTRL_GUEST_OFFLOADS,
        ];
        net.iter().fold(F_VERSION_1 | F_INDIRECT_DESC | F_EVENT_IDX | F_RING_RESET, |all, bit| {
            all | 1 << bit
        })
    }

    /// Accepting indirect descriptors or queue reset only allows the driver
    /// to use them; using one is reported (`Queue::pop`, the transport). The
    /// event index is the core's (`VirtioCore::act`).
    fn modelled_features(&self) -> u64 {
        F_VERSION_1
            | F_INDIRECT_DESC
            | F_EVENT_IDX
            | F_RING_RESET
            | 1 << VIRTIO_NET_F_MAC
            | 1 << VIRTIO_NET_F_STATUS
            | 1 << VIRTIO_NET_F_MRG_RXBUF
    }

    fn queue_sizes(&self) -> &'static [u32] {
        &[256, 256, 64]
    }

    /// `struct virtio_net_config` up to `status`; all ones after it.
    fn read_config(&self, offset: u64, size: u64) -> u64 {
        let mut config = [0xffu8; CONFIG_LEN];
        config[..6].copy_from_slice(&self.mac);
        config[6..8].copy_from_slice(&(VIRTIO_NET_S_LINK_UP as u16).to_le_bytes());
        let mut value = 0u64;
        for i in (0..size as usize).rev() {
            value =
                value << 8 | u64::from(config.get(offset as usize + i).copied().unwrap_or(0xff));
        }
        value
    }

    fn reset(&mut self) {
        self.arrived.clear();
        self.receive_pending = false;
    }

    /// When frames arrive, the device looks at the receive queue itself.
    fn pending_queue(&mut self) -> Option<usize> {
        std::mem::take(&mut self.receive_pending).then_some(RECEIVEQ)
    }

    fn notify<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        index: usize,
        queue: &mut Queue,
    ) -> InterpResult<'tcx> {
        let header_len = header_len(queue.driver_features);
        match index {
            TRANSMITQ =>
                while let Some(chain) = queue.pop(this)? {
                    if !chain.writable.is_empty() {
                        throw_unsup_format!(
                            "virtio-net: the transmit chain at {} has a device-writable buffer",
                            chain.head
                        );
                    }
                    let mut packet = Vec::new();
                    for desc in &chain.readable {
                        packet.extend(guest_read(this, desc.addr, desc.len as usize)?);
                    }
                    if packet.len() < header_len {
                        throw_unsup_format!(
                            "virtio-net: the packet at {} is {} bytes, shorter than its header",
                            chain.head,
                            packet.len()
                        );
                    }
                    // `flags` and `gso_type`, the first two bytes of the header.
                    if packet[0] != 0 || u32::from(packet[1]) != VIRTIO_NET_HDR_GSO_NONE {
                        throw_unsup_format!(
                            "virtio-net: the packet at {} asks for a checksum or segmentation offload (flags {:#x}, gso_type {:#x}), which the device does not offer",
                            chain.head,
                            packet[0],
                            packet[1]
                        );
                    }
                    queue.push(this, chain.head, 0)?;
                    self.transmit(packet.split_off(header_len));
                },
            RECEIVEQ =>
                while let Some(frame) = self.arrived.front() {
                    // A frame waits until the driver has a buffer for it.
                    let Some(chain) = queue.pop(this)? else { break };
                    if !chain.readable.is_empty() {
                        throw_unsup_format!(
                            "virtio-net: the receive chain at {} has a device-readable buffer",
                            chain.head
                        );
                    }
                    let mut packet = vec![0u8; header_len];
                    if header_len > NUM_BUFFERS {
                        packet[NUM_BUFFERS..].copy_from_slice(&1u16.to_le_bytes());
                    }
                    packet.extend_from_slice(frame);
                    let room: usize = chain.writable.iter().map(|desc| desc.len as usize).sum();
                    if room < packet.len() {
                        throw_unsup_format!(
                            "virtio-net: a packet of {} bytes does not fit in the {room} bytes of the receive chain at {}; spreading it over several chains is not modelled",
                            packet.len(),
                            chain.head
                        );
                    }
                    let mut rest = &packet[..];
                    for desc in &chain.writable {
                        let (now, later) = rest.split_at(rest.len().min(desc.len as usize));
                        guest_write(this, desc.addr, now)?;
                        rest = later;
                    }
                    queue.push(this, chain.head, packet.len() as u32)?;
                    self.arrived.pop_front();
                },
            _ =>
                throw_unsup_format!(
                    "virtio-net: queue {index} is the control queue, which only exists with VIRTIO_NET_F_CTRL_VQ"
                ),
        }
        interp_ok(())
    }
}
