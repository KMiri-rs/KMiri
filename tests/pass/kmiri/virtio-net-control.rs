//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-net.toml -Zmiri-permissive-provenance

//! The control queue of the network device and the receive filter it sets,
//! as QEMU's: the receive mode, the MAC table and address, and the VLAN
//! table; the classes the device does not model fail; a reset makes the
//! device promiscuous again, with the address of its config entry.

#[path = "../../../dev/test_utils/virtio_net.rs"]
mod utils;

use std::hint::spin_loop;

use utils::*;

const OK: u8 = 0;
const ERR: u8 = 1;
const RX: u8 = 0;
const PROMISC: u8 = 0;
const ALLMULTI: u8 = 1;
const ALLUNI: u8 = 2;
const NOMULTI: u8 = 3;
const NOUNI: u8 = 4;
const NOBCAST: u8 = 5;
const MAC: u8 = 1;
const TABLE_SET: u8 = 0;
const ADDR_SET: u8 = 1;
const VLAN: u8 = 2;
const VLAN_ADD: u8 = 0;
const VLAN_DEL: u8 = 1;

/// The device's address (its config entry's), and others.
const OWN: [u8; 6] = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];
const OTHER: [u8; 6] = [0x52, 0x54, 0x00, 0x12, 0x34, 0x57];
const THIRD: [u8; 6] = [0x52, 0x54, 0x00, 0x12, 0x34, 0x58];
const NEW: [u8; 6] = [0x52, 0x54, 0x00, 0xab, 0xcd, 0xef];
const GROUP: [u8; 6] = [0x01, 0x00, 0x5e, 0x00, 0x00, 0x01];
const GROUP2: [u8; 6] = [0x01, 0x00, 0x5e, 0x00, 0x00, 0x02];
const BROADCAST: [u8; 6] = [0xff; 6];

const FEATURES: u64 =
    F_VERSION_1 | F_MAC | F_STATUS | F_CTRL_VQ | F_CTRL_RX | F_CTRL_RX_EXTRA | F_CTRL_MAC_ADDR;
const QUEUES: [usize; 3] = [RECEIVEQ, TRANSMITQ, CONTROLQ];

/// Offers one receive buffer and transmits `dropped`, then `kept`: asserts
/// that `kept` is what arrives in the buffer, so the filter dropped every
/// frame of `dropped` without taking it.
unsafe fn only(dropped: &[Vec<u8>], kept: &[u8]) {
    unsafe {
        let before = used_idx(RECEIVEQ);
        offer(RECEIVEQ, 0, RECV, 1526, true, RECEIVEQ);
        for frame in dropped {
            transmit(0, 0, frame);
        }
        transmit(0, 0, kept);
        while used_idx(RECEIVEQ) == before {
            spin_loop();
        }
        let (head, len) = used(RECEIVEQ, before as usize % QUEUE_SIZE);
        assert_eq!((head, len as usize), (0, HEADER_LEN + kept.len()));
        assert_eq!(get(RECV + HEADER_LEN, kept.len()), kept);
    }
}

/// A frame of 60 bytes to `dest`, tagged with VLAN `vid`.
fn tagged(dest: [u8; 6], vid: u16) -> Vec<u8> {
    let mut frame = frame_to(dest, 60, vid as u8);
    frame.splice(12..12, [0x81, 0x00, (vid >> 8) as u8, vid as u8]);
    frame.truncate(60);
    frame
}

/// The data of `VIRTIO_NET_CTRL_MAC_TABLE_SET`.
fn mac_table(unicast: &[[u8; 6]], multicast: &[[u8; 6]]) -> Vec<u8> {
    let mut data = Vec::new();
    for table in [unicast, multicast] {
        data.extend_from_slice(&(table.len() as u32).to_le_bytes());
        data.extend(table.iter().flatten());
    }
    data
}

fn main() {
    unsafe {
        init_net(FEATURES, &QUEUES);

        // Promiscuous after a reset: a frame for another address arrives.
        only(&[], &frame_to(OTHER, 60, 1));

        // Not promiscuous: the device's address and broadcast arrive, another
        // address and a multicast address not in the table do not.
        assert_eq!(control(RX, PROMISC, &[0]), OK);
        only(&[frame_to(OTHER, 60, 2)], &frame_to(OWN, 60, 3));
        only(&[frame_to(GROUP, 60, 4)], &frame_to(BROADCAST, 60, 5));
        assert_eq!(control(RX, NOBCAST, &[1]), OK);
        only(&[frame_to(BROADCAST, 60, 6)], &frame_to(OWN, 60, 7));
        assert_eq!(control(RX, NOBCAST, &[0]), OK);

        // The MAC table: its unicast and multicast addresses arrive.
        assert_eq!(control(MAC, TABLE_SET, &mac_table(&[OTHER], &[GROUP])), OK);
        only(&[frame_to(THIRD, 60, 8)], &frame_to(OTHER, 60, 9));
        only(&[frame_to(GROUP2, 60, 10)], &frame_to(GROUP, 60, 11));
        // All multicast; no multicast, which comes first; no unicast, not
        // even the device's address; all unicast.
        assert_eq!(control(RX, ALLMULTI, &[1]), OK);
        only(&[], &frame_to(GROUP2, 60, 12));
        assert_eq!(control(RX, NOMULTI, &[1]), OK);
        only(&[frame_to(GROUP, 60, 13)], &frame_to(OWN, 60, 14));
        assert_eq!(control(RX, NOMULTI, &[0]), OK);
        assert_eq!(control(RX, ALLMULTI, &[0]), OK);
        assert_eq!(control(RX, NOUNI, &[1]), OK);
        only(&[frame_to(OWN, 60, 15), frame_to(OTHER, 60, 16)], &frame_to(GROUP, 60, 17));
        assert_eq!(control(RX, NOUNI, &[0]), OK);
        assert_eq!(control(RX, ALLUNI, &[1]), OK);
        only(&[], &frame_to(THIRD, 60, 18));
        assert_eq!(control(RX, ALLUNI, &[0]), OK);

        // A unicast table of more than 64 entries overflows: every unicast
        // address arrives.
        let many: Vec<[u8; 6]> = (0..65).map(|i| [0x52, 0x54, 0x01, 0x00, 0x00, i]).collect();
        assert_eq!(control(MAC, TABLE_SET, &mac_table(&many, &[])), OK);
        only(&[], &frame_to(THIRD, 60, 19));
        // A malformed table fails and leaves the filter as it was: here the
        // multicast table says 2 entries and has 1.
        let mut malformed = mac_table(&[], &[GROUP]);
        malformed[4] = 2;
        assert_eq!(control(MAC, TABLE_SET, &malformed), ERR);
        only(&[], &frame_to(THIRD, 60, 20));
        assert_eq!(control(MAC, TABLE_SET, &mac_table(&[], &[])), OK);
        only(&[frame_to(THIRD, 60, 21)], &frame_to(OWN, 60, 22));

        // The MAC address: the configuration space shows it, and frames for
        // it arrive, no longer those for the old one. It is exactly 6 bytes.
        assert_eq!(control(MAC, ADDR_SET, &NEW), OK);
        assert_eq!(get(DEVICE + CONFIG, 6), NEW);
        only(&[frame_to(OWN, 60, 23)], &frame_to(NEW, 60, 24));
        assert_eq!(control(MAC, ADDR_SET, &NEW[..5]), ERR);

        // The VLAN table has every VLAN until one is deleted.
        assert_eq!(control(VLAN, VLAN_DEL, &5u16.to_le_bytes()), OK);
        only(&[tagged(NEW, 5)], &tagged(NEW, 6));
        assert_eq!(control(VLAN, VLAN_ADD, &5u16.to_le_bytes()), OK);
        only(&[], &tagged(NEW, 5));
        assert_eq!(control(VLAN, VLAN_DEL, &4096u16.to_le_bytes()), ERR);
        assert_eq!(control(VLAN, VLAN_DEL, &7u16.to_le_bytes()), OK);

        // What fails: unknown commands and classes, a command without its
        // data, and the classes of what the device does not model (the
        // announcement, the queue pairs, the offloads).
        assert_eq!(control(RX, 6, &[1]), ERR);
        assert_eq!(control(RX, PROMISC, &[]), ERR);
        assert_eq!(control(MAC, 2, &[]), ERR);
        assert_eq!(control(VLAN, 2, &5u16.to_le_bytes()), ERR);
        assert_eq!(control(3, 0, &[]), ERR);
        assert_eq!(control(4, 0, &1u16.to_le_bytes()), ERR);
        assert_eq!(control(5, 0, &0u64.to_le_bytes()), ERR);
        assert_eq!(control(0xff, 0, &[]), ERR);

        // A reset: promiscuous again, with the address of the config entry.
        // It keeps the VLAN table.
        reset_net(FEATURES, &QUEUES);
        assert_eq!(get(DEVICE + CONFIG, 6), OWN);
        only(&[], &frame_to(OTHER, 60, 25));
        assert_eq!(control(RX, PROMISC, &[0]), OK);
        only(&[frame_to(NEW, 60, 26), tagged(OWN, 7)], &tagged(OWN, 8));

        // The filter looks at a frame once a buffer is available for it, not
        // when it arrives: a frame for another address that waits while the
        // device is not promiscuous arrives if it is by then.
        let waiting = frame_to(OTHER, 60, 27);
        transmit(0, 0, &waiting);
        for _ in 0..100 {
            spin_loop();
        }
        assert_eq!(control(RX, PROMISC, &[1]), OK);
        let before = used_idx(RECEIVEQ);
        offer(RECEIVEQ, 0, RECV, 1526, true, RECEIVEQ);
        assert_eq!(used_idx(RECEIVEQ), before.wrapping_add(1), "the waiting frame arrives at once");
        assert_eq!(get(RECV + HEADER_LEN, 60), waiting);
    }
}
