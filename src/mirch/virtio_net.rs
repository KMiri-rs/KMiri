//! A virtio network device (VIRTIO 1.3, section 5.1) on the virtio MMIO
//! transport (`virtio_mmio.rs`), at the physical address that a
//! `[[virtio_net]]` entry of the KMiri config gives.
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
//!   (`dev/qemu-reference/pci-virtio-net`). Modelled: `MAC`, `STATUS`,
//!   `MRG_RXBUF`, `CTRL_VQ`, `CTRL_RX`, `CTRL_RX_EXTRA` and `CTRL_MAC_ADDR`. A
//!   driver that accepts another one is reported
//!   (`VirtioDevice::modelled_features`).
//! - Queues: receive (256 entries), transmit (256), control (64).
//! - The control queue, as QEMU's (`virtio_net_handle_ctrl_iov`), whatever
//!   features the driver accepted: a command is a header (class, command)
//!   and its data in the device-readable buffers, and the device writes one
//!   byte of status, `VIRTIO_NET_OK` or `VIRTIO_NET_ERR`. The receive mode
//!   (`VIRTIO_NET_CTRL_RX`, all six commands), the MAC address and the MAC
//!   table (`VIRTIO_NET_CTRL_MAC`) and the VLAN table (`VIRTIO_NET_CTRL_VLAN`)
//!   set the receive filter. The other classes fail as on QEMU with the
//!   features this device offers: an announcement acknowledges
//!   `VIRTIO_NET_S_ANNOUNCE`, which it never sets (it is never migrated);
//!   there is one queue pair; and offloads need `CTRL_GUEST_OFFLOADS`, which
//!   is not modelled, and a backend with the header. A chain without room
//!   for the header or the status is reported (QEMU marks the device broken).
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
//!   device, so every frame the driver transmits is received again.
//!   `peer = "none"` drops the frames, as an unconnected port does. Frames
//!   wait in the device until the driver has made receive buffers available;
//!   the device then uses them without another notification. The receive
//!   filter looks at a frame once a buffer is available and drops it without
//!   taking the buffer (QEMU's `virtio_net_receive_rcu` and
//!   `receive_filter`). After a reset it lets everything through
//!   (promiscuous) and the MAC address is the config entry's; the VLAN table
//!   has every VLAN until the driver deletes one, and a reset keeps it, as
//!   on QEMU when `CTRL_VLAN`, which is not modelled, is not accepted.

use std::collections::VecDeque;

use serde::Deserialize;
use virtio_bindings::virtio_net::{
    VIRTIO_NET_CTRL_MAC, VIRTIO_NET_CTRL_MAC_ADDR_SET, VIRTIO_NET_CTRL_MAC_TABLE_SET,
    VIRTIO_NET_CTRL_RX, VIRTIO_NET_CTRL_RX_ALLMULTI, VIRTIO_NET_CTRL_RX_ALLUNI,
    VIRTIO_NET_CTRL_RX_NOBCAST, VIRTIO_NET_CTRL_RX_NOMULTI, VIRTIO_NET_CTRL_RX_NOUNI,
    VIRTIO_NET_CTRL_RX_PROMISC, VIRTIO_NET_CTRL_VLAN, VIRTIO_NET_CTRL_VLAN_ADD,
    VIRTIO_NET_CTRL_VLAN_DEL, VIRTIO_NET_ERR, VIRTIO_NET_F_CTRL_GUEST_OFFLOADS,
    VIRTIO_NET_F_CTRL_MAC_ADDR, VIRTIO_NET_F_CTRL_RX, VIRTIO_NET_F_CTRL_RX_EXTRA,
    VIRTIO_NET_F_CTRL_VLAN, VIRTIO_NET_F_CTRL_VQ, VIRTIO_NET_F_GUEST_ANNOUNCE, VIRTIO_NET_F_MAC,
    VIRTIO_NET_F_MRG_RXBUF, VIRTIO_NET_F_STATUS, VIRTIO_NET_HDR_GSO_NONE, VIRTIO_NET_OK,
    VIRTIO_NET_S_LINK_UP, virtio_net_hdr_v1,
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
/// The addresses the MAC table holds, unicast and multicast together (QEMU's
/// `MAC_TABLE_ENTRIES`).
const MAC_TABLE_ENTRIES: usize = 64;
/// The VLAN IDs (QEMU's `MAX_VLAN`).
const MAX_VLAN: usize = 1 << 12;

/// What the receive filter lets through, which the control queue sets
/// (QEMU's `promisc` to `nobcast` and `mac_table`).
struct RxFilter {
    promisc: bool,
    allmulti: bool,
    alluni: bool,
    nomulti: bool,
    nouni: bool,
    nobcast: bool,
    /// The MAC table: unicast addresses, then, from `first_multi`, multicast
    /// ones.
    macs: Vec<[u8; 6]>,
    first_multi: usize,
    uni_overflow: bool,
    multi_overflow: bool,
}

impl Default for RxFilter {
    /// The filter after a reset (QEMU's `virtio_net_reset`): promiscuous.
    fn default() -> Self {
        RxFilter {
            promisc: true,
            allmulti: false,
            alluni: false,
            nomulti: false,
            nouni: false,
            nobcast: false,
            macs: Vec::new(),
            first_multi: 0,
            uni_overflow: false,
            multi_overflow: false,
        }
    }
}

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
    /// The number of its interrupt line (`irq.rs`).
    pub irq: u32,
    /// The nanoseconds from a notification until the device acts on it, as
    /// for `[[virtio_blk]]`.
    #[serde(default = "super::virtio::default_delay")]
    pub delay: u64,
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
    /// The MAC address of the config entry, which a reset restores.
    config_mac: [u8; 6],
    /// The MAC address, which `VIRTIO_NET_CTRL_MAC_ADDR_SET` changes.
    mac: [u8; 6],
    peer: VirtioNetPeer,
    filter: RxFilter,
    /// The VLAN table: a bit for each VLAN ID.
    vlans: [u32; MAX_VLAN / 32],
    /// The frames that arrived and wait for receive buffers.
    arrived: VecDeque<Vec<u8>>,
    /// Frames arrived and the receive queue has not been looked at since.
    receive_pending: bool,
}

impl VirtioNet {
    /// A device with the MAC address `mac`, which the config check has parsed.
    pub fn new(mac: &str, peer: VirtioNetPeer) -> Self {
        let mac = parse_mac(mac).expect("the config check parses the MAC address");
        VirtioNet {
            config_mac: mac,
            mac,
            peer,
            filter: RxFilter::default(),
            vlans: [u32::MAX; MAX_VLAN / 32],
            arrived: VecDeque::new(),
            receive_pending: false,
        }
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

    /// A command on the control queue (QEMU's `virtio_net_handle_ctrl_iov`):
    /// whether it succeeded.
    fn control(&mut self, class: u8, command: u8, data: &[u8]) -> bool {
        match u32::from(class) {
            VIRTIO_NET_CTRL_RX => self.rx_mode(command, data),
            VIRTIO_NET_CTRL_MAC => self.mac_command(command, data),
            VIRTIO_NET_CTRL_VLAN => self.vlan_command(command, data),
            // The announcement, the queue pairs and the offloads fail with
            // the features this device offers (see the module docs), and so
            // does an unknown class.
            _ => false,
        }
    }

    /// `VIRTIO_NET_CTRL_RX` (QEMU's `virtio_net_handle_rx_mode`): the first
    /// byte of the data switches one flag of the filter.
    fn rx_mode(&mut self, command: u8, data: &[u8]) -> bool {
        let Some(&on) = data.first() else { return false };
        let filter = &mut self.filter;
        let flag = match u32::from(command) {
            VIRTIO_NET_CTRL_RX_PROMISC => &mut filter.promisc,
            VIRTIO_NET_CTRL_RX_ALLMULTI => &mut filter.allmulti,
            VIRTIO_NET_CTRL_RX_ALLUNI => &mut filter.alluni,
            VIRTIO_NET_CTRL_RX_NOMULTI => &mut filter.nomulti,
            VIRTIO_NET_CTRL_RX_NOUNI => &mut filter.nouni,
            VIRTIO_NET_CTRL_RX_NOBCAST => &mut filter.nobcast,
            _ => return false,
        };
        *flag = on != 0;
        true
    }

    /// `VIRTIO_NET_CTRL_MAC` (QEMU's `virtio_net_handle_mac`): the MAC
    /// address, exactly 6 bytes, or the MAC table.
    fn mac_command(&mut self, command: u8, data: &[u8]) -> bool {
        match u32::from(command) {
            VIRTIO_NET_CTRL_MAC_ADDR_SET =>
                match data.try_into() {
                    Ok(mac) => {
                        self.mac = mac;
                        true
                    }
                    Err(_) => false,
                },
            VIRTIO_NET_CTRL_MAC_TABLE_SET => self.mac_table(data),
            _ => false,
        }
    }

    /// `VIRTIO_NET_CTRL_MAC_TABLE_SET`: the unicast table, then the multicast
    /// one, each a count (a little-endian `u32`) and that many addresses; the
    /// multicast table ends the data. A table that does not fit in the
    /// entries left sets its overflow flag instead. A malformed command
    /// leaves the filter as it was.
    fn mac_table(&mut self, data: &[u8]) -> bool {
        let mut macs: Vec<[u8; 6]> = Vec::new();
        let mut first_multi = 0;
        let mut overflow = [false; 2];
        let mut rest = data;
        for (table, overflow) in overflow.iter_mut().enumerate() {
            let Some((count, after)) = rest.split_first_chunk::<4>() else { return false };
            let entries = u32::from_le_bytes(*count);
            // QEMU multiplies in `uint32_t`.
            let len = entries.wrapping_mul(6) as usize;
            let fits = if table == 0 { len <= after.len() } else { len == after.len() };
            if !fits {
                return false;
            }
            if entries as usize <= MAC_TABLE_ENTRIES - macs.len() {
                macs.extend(
                    after[..len].chunks_exact(6).map(|mac| <[u8; 6]>::try_from(mac).unwrap()),
                );
            } else {
                *overflow = true;
            }
            rest = &after[len..];
            if table == 0 {
                first_multi = macs.len();
            }
        }
        let [uni_overflow, multi_overflow] = overflow;
        let filter = &mut self.filter;
        filter.macs = macs;
        filter.first_multi = first_multi;
        filter.uni_overflow = uni_overflow;
        filter.multi_overflow = multi_overflow;
        true
    }

    /// `VIRTIO_NET_CTRL_VLAN` (QEMU's `virtio_net_handle_vlan_table`): adds
    /// the VLAN ID in the first two bytes (little-endian) to the table, or
    /// deletes it.
    fn vlan_command(&mut self, command: u8, data: &[u8]) -> bool {
        let Some(vid) = data.first_chunk::<2>() else { return false };
        let vid = usize::from(u16::from_le_bytes(*vid));
        if vid >= MAX_VLAN {
            return false;
        }
        let bit = 1u32 << (vid & 0x1f);
        match u32::from(command) {
            VIRTIO_NET_CTRL_VLAN_ADD => self.vlans[vid >> 5] |= bit,
            VIRTIO_NET_CTRL_VLAN_DEL => self.vlans[vid >> 5] &= !bit,
            _ => return false,
        }
        true
    }

    /// Whether the receive filter lets `frame` through (QEMU's
    /// `receive_filter`; the frame comes without a header). A frame too
    /// short for the fields it looks at is reported.
    fn accepts<'tcx>(&self, frame: &[u8]) -> InterpResult<'tcx, bool> {
        let filter = &self.filter;
        if filter.promisc {
            return interp_ok(true);
        }
        let tagged = frame.get(12..14) == Some(&[0x81, 0x00][..]);
        let needed = if tagged { 16 } else { 14 };
        if frame.len() < needed {
            throw_unsup_format!(
                "virtio-net: the receive filter looks at the first {needed} bytes of a frame of {} bytes",
                frame.len()
            );
        }
        if tagged {
            let vid = usize::from(u16::from_be_bytes([frame[14], frame[15]]) & 0xfff);
            if self.vlans[vid >> 5] & 1 << (vid & 0x1f) == 0 {
                return interp_ok(false);
            }
        }
        let dest: [u8; 6] = frame[..6].try_into().unwrap();
        let accepted = if dest[0] & 1 != 0 {
            // Multicast, broadcast among it.
            if dest == [0xff; 6] {
                !filter.nobcast
            } else if filter.nomulti {
                false
            } else if filter.allmulti || filter.multi_overflow {
                true
            } else {
                filter.macs[filter.first_multi..].contains(&dest)
            }
        } else if filter.nouni {
            false
        } else if filter.alluni || filter.uni_overflow {
            true
        } else {
            dest == self.mac || filter.macs[..filter.first_multi].contains(&dest)
        };
        interp_ok(accepted)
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
            | 1 << VIRTIO_NET_F_CTRL_VQ
            | 1 << VIRTIO_NET_F_CTRL_RX
            | 1 << VIRTIO_NET_F_CTRL_RX_EXTRA
            | 1 << VIRTIO_NET_F_CTRL_MAC_ADDR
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
        self.mac = self.config_mac;
        self.filter = RxFilter::default();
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
                    // A frame waits until the driver has a buffer for it; the
                    // filter drops it then, without taking the buffer.
                    if !queue.has_available(this)? {
                        break;
                    }
                    if !self.accepts(frame)? {
                        self.arrived.pop_front();
                        continue;
                    }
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
            // The control queue, the last of `queue_sizes`.
            _ =>
                while let Some(chain) = queue.pop(this)? {
                    let mut request = Vec::new();
                    for desc in &chain.readable {
                        request.extend(guest_read(this, desc.addr, desc.len as usize)?);
                    }
                    let status = chain.writable.iter().find(|desc| desc.len > 0);
                    let (Some(status), [class, command, data @ ..]) = (status, &request[..]) else {
                        throw_unsup_format!(
                            "virtio-net: the control chain at {} has {} device-readable bytes and {} device-writable ones; a command needs a header of 2 bytes and a status byte",
                            chain.head,
                            request.len(),
                            chain.writable.iter().map(|desc| u64::from(desc.len)).sum::<u64>()
                        );
                    };
                    let done = self.control(*class, *command, data);
                    let ack = if done { VIRTIO_NET_OK } else { VIRTIO_NET_ERR };
                    guest_write(this, status.addr, &[ack as u8])?;
                    queue.push(this, chain.head, 1)?;
                },
        }
        interp_ok(())
    }
}
