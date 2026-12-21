#!/usr/bin/env python3
"""Writes the reference guests and KMiri tests that use a device's virtqueues.

    dev/qemu-reference/gen_queues.py KMIRI_DIR

`gen.py` compares what a driver reads from a device's registers. The scripts
here go on from there: they set the queues up, give the device buffers, and
look at what it did with them. As there, the guest
(`dev/qemu-reference/NAME/NAME_guest.c`, run by `common/run.sh NAME`) and the
test (`tests/pass/kmiri/qemu-ref-NAME.rs`) are written from one list of steps,
and the expected output of the test is what the guest printed on QEMU.

The rings and buffers are in a region of 64 KiB, zero at first, that the
device may reach: `mem` of the guest (`common/guest_queues.h`), and pages that
the test hands to the device (`dev/test_utils/qemu_ref_queues.rs`). It is not
at the same address in the two, so a step names a place in it by its offset
and no address is printed.
"""
import json, os, sys

# Steps:
#   ("#", text)                    a comment
#   ("wr32", addr, value)          to a register; also wr16 and wr8
#   ("rd32", name, addr)           prints a register; also rd16 and rd8
#   ("rdmask", name, addr, mask)   prints some bits of a 4-byte register
#   ("wraddr", addr, off)          the address of mem + off, to a register pair
#   ("m64", off, value)            to memory; also m32, m16 and m8
#   ("maddr", off, target)         the address of mem + target, to memory
#   ("fill", off, len, seed)       bytes that depend on `seed` and their place;
#                                  zeros if it is None
#   ("text", off, string)          the string, to memory
#   ("mr32", name, off)            prints memory; also mr16 and mr8
#   ("hash", name, off, len)       prints a hash (FNV-1a) of memory
#   ("wait", off, value)           until the 2 bytes at mem + off are `value`
#   ("settle",)                    long enough for the device to act

# The last virtio MMIO slot of QEMU's RISC-V `virt` machine, which the first
# device on the command line gets.
DEVICE = 0x10008000
QEMU_MMIO = "-global virtio-mmio.force-legacy=false "

QUEUE_SIZE = 16
F_NEXT, F_WRITE = 1, 2
# The rings of queue `q` are on page `q`; the buffers of the scripts follow.
AVAIL, USED, BUFFERS = 0x200, 0x300, 0x4000

class Driver:
    """A driver of the device, as the steps it makes."""

    def __init__(self):
        self.steps = []

    def note(self, *lines):
        self.steps += [("#", line) for line in lines]

    def reg(self, name, offset, size=4):
        self.steps.append((f"rd{8 * size}", name, DEVICE + offset))

    def set(self, offset, value, size=4):
        self.steps.append((f"wr{8 * size}", DEVICE + offset, value))

    def add(self, *step):
        self.steps.append(step)

    def identify(self, queues, config_words, features=True):
        """`queues`: the numbers of the queues to ask for."""
        self.note("Who it is; a reset; its features, queues and configuration.")
        for name, offset in [("magic", 0), ("version", 4), ("device-id", 8), ("vendor", 0xc)]:
            self.reg(name, offset)
        self.set(0x070, 0)
        for word in (0, 1) if features else ():
            self.set(0x014, word)
            self.reg(f"features.{word}", 0x010)
        for q in queues:
            self.set(0x030, q)
            self.reg(f"queue{q}.max", 0x034)
        for i in range(config_words):
            self.reg(f"config.{4 * i:02x}", 0x100 + 4 * i)
        self.reg("config-generation", 0x0fc)

    def accept(self, features):
        """Reset, acknowledge, driver, the features, features OK."""
        self.set(0x070, 0)
        self.set(0x070, 1)
        self.set(0x070, 3)
        for word in (0, 1):
            self.set(0x024, word)
            self.set(0x020, features >> 32 * word & 0xffffffff)
        self.set(0x070, 0x0b)

    def start(self, features, queues):
        """The initialization of VIRTIO 1.3, 3.1.1, with new rings."""
        self.accept(features)
        for q in queues:
            rings = 0x1000 * q
            self.add("fill", rings, 0x1000, None)
            self.set(0x030, q)
            self.set(0x038, QUEUE_SIZE)
            self.add("wraddr", DEVICE + 0x080, rings)
            self.add("wraddr", DEVICE + 0x090, rings + AVAIL)
            self.add("wraddr", DEVICE + 0x0a0, rings + USED)
            self.set(0x044, 1)
        self.set(0x070, 0x0f)
        self.next_desc = {q: 0 for q in queues}
        self.avail = {q: 0 for q in queues}
        self.used = {q: 0 for q in queues}

    def offer(self, q, chain, notify=True):
        """Makes `chain`, a list of (offset, length, flags), available."""
        rings, head = 0x1000 * q, self.next_desc[q]
        for i, (off, length, flags) in enumerate(chain):
            at = rings + 16 * ((head + i) % QUEUE_SIZE)
            more = i + 1 < len(chain)
            self.add("maddr", at, off)
            self.add("m32", at + 8, length)
            self.add("m16", at + 12, flags | (F_NEXT if more else 0))
            self.add("m16", at + 14, (head + i + 1) % QUEUE_SIZE if more else 0)
        self.next_desc[q] = (head + len(chain)) % QUEUE_SIZE
        self.add("m16", rings + AVAIL + 4 + 2 * (self.avail[q] % QUEUE_SIZE), head)
        self.avail[q] += 1
        self.add("m16", rings + AVAIL + 2, self.avail[q])
        if notify:
            self.notify(q)

    def notify(self, q):
        self.set(0x050, q)

    def returned(self, name, q, count=1):
        """Waits until the device returned `count` more chains. Prints one;
        several may come back in any order, which is not compared."""
        rings = 0x1000 * q
        self.add("wait", rings + USED + 2, self.used[q] + count)
        if count == 1:
            at = rings + USED + 4 + 8 * (self.used[q] % QUEUE_SIZE)
            self.add("mr32", f"{name}.used-id", at)
            self.add("mr32", f"{name}.used-len", at + 4)
        self.used[q] += count

    def interrupt(self, name):
        """Prints the interrupt status, and acknowledges it."""
        self.reg(f"{name}.interrupt", 0x060)
        self.set(0x064, 3)

VERSION_1 = 1 << 32

# virtio-blk

BLK_IN, BLK_OUT, BLK_FLUSH, BLK_GET_ID = 0, 1, 4, 8
F_FLUSH = 1 << 9
HEADERS, DATA = BUFFERS, BUFFERS + 0x1000

def blk_header(d, at, kind, sector):
    """A request's header; the byte behind it is where most put the status."""
    d.add("m32", at, kind)
    d.add("m32", at + 4, 0)
    d.add("m64", at + 8, sector)
    d.add("m8", at + 16, 0xff)
    return at

def riscv_virtio_blk():
    d = Driver()
    d.identify([0, 1], 2, features=False)
    d.reg("status", 0x070)
    d.note("The features KMiri's device models (it offers fewer than QEMU's: see the", "README), and a read-only disk, which this is not.")
    d.set(0x014, 1)
    d.add("rdmask", "features.version-1", DEVICE + 0x010, 1)
    d.set(0x014, 0)
    d.add("rdmask", "features.read-only", DEVICE + 0x010, 1 << 5)
    d.add("rdmask", "features.flush", DEVICE + 0x010, F_FLUSH)

    def submit(kind, sector, data, slot=0, notify=True):
        """A request; `data` is a list of (offset, length)."""
        at = blk_header(d, HEADERS + 0x20 * slot, kind, sector)
        flags = 0 if kind & 1 else F_WRITE
        d.offer(0, [(at, 16, 0)] + [(off, n, flags) for off, n in data] + [(at + 16, 1, F_WRITE)], notify)

    def request(name, kind, sector, data):
        submit(kind, sector, data)
        d.returned(name, 0)
        d.add("mr8", f"{name}.status", HEADERS + 16)
        d.interrupt(name)

    def read(name, sector, data):
        """A read into buffers that hold something else."""
        for i, (off, n) in enumerate(data):
            d.add("fill", off, n, 0xa0 + i)
        request(name, BLK_IN, sector, data)
        for i, (off, n) in enumerate(data):
            d.add("hash", f"{name}.data{i}", off, n)

    d.start(VERSION_1, [0])
    d.reg("status.driver-ok", 0x070)
    d.reg("queue0.ready", 0x044)
    d.note("The whole disk written; sectors of it read, and written again.")
    d.add("fill", DATA, 4096, 1)
    d.add("hash", "sector-1", DATA + 512, 512)
    request("write-disk", BLK_OUT, 0, [(DATA, 4096)])
    read("read", 1, [(DATA, 512)])
    read("read-two-buffers", 2, [(DATA, 512), (DATA + 0x800, 1024)])
    d.add("fill", DATA, 512, 2)
    d.add("hash", "sector-3.new", DATA, 512)
    request("write", BLK_OUT, 3, [(DATA, 512)])
    read("read-back", 2, [(DATA, 512), (DATA + 0x800, 512), (DATA + 0x400, 512)])
    d.note("Three requests with one notification; a notification of nothing.")
    for i, sector in enumerate([0, 1, 4]):
        submit(BLK_IN, sector, [(DATA + 0x200 * i, 512)], slot=i, notify=False)
    d.notify(0)
    d.returned("batch", 0, 3)
    for i in range(3):
        d.add("mr8", f"batch.{i}.status", HEADERS + 0x20 * i + 16)
    d.add("hash", "batch.data", DATA, 1536)
    d.interrupt("batch")
    d.notify(0)
    d.add("settle")
    d.add("mr16", "nothing.used-idx", USED + 2)
    d.interrupt("nothing")
    d.note("A driver that wants no interrupt (VIRTQ_AVAIL_F_NO_INTERRUPT).")
    d.add("m16", AVAIL, 1)
    read("no-interrupt", 5, [(DATA, 512)])
    d.add("m16", AVAIL, 0)
    d.note("Requests that fail: beyond the disk, across its end, not whole sectors.")
    read("beyond", 8, [(DATA, 512)])
    read("across", 7, [(DATA, 1024)])
    d.add("fill", DATA, 1024, 3)
    request("write-beyond", BLK_OUT, 8, [(DATA, 512)])
    request("write-across", BLK_OUT, 7, [(DATA, 1024)])
    read("read-part", 0, [(DATA, 100)])
    request("write-part", BLK_OUT, 0, [(DATA, 100)])
    read("unchanged", 7, [(DATA, 512)])
    d.note("Other requests: an unknown type, the disk's name, a flush.")
    d.add("fill", DATA, 512, 0xa0)
    request("unknown", 98, 0, [(DATA, 512)])
    d.add("hash", "unknown.data0", DATA, 512)
    d.add("fill", DATA, 20, 0xa0)
    request("get-id", BLK_GET_ID, 0, [(DATA, 20)])
    d.add("hash", "get-id.data0", DATA, 20)
    request("flush", BLK_FLUSH, 0, [])
    d.note("A reset: the queue is gone, the disk is not.")
    d.set(0x070, 0)
    d.reg("reset.status", 0x070)
    d.reg("reset.queue0.ready", 0x044)
    d.reg("reset.interrupt", 0x060)
    d.start(VERSION_1, [0])
    read("after-reset", 3, [(DATA, 512)])
    d.note("A driver that accepts VIRTIO_BLK_F_FLUSH.")
    d.start(VERSION_1 | F_FLUSH, [0])
    d.reg("flush-accepted.driver-ok", 0x070)
    d.add("fill", DATA, 512, 4)
    request("flush-accepted.write", BLK_OUT, 6, [(DATA, 512)])
    request("flush-accepted.flush", BLK_FLUSH, 0, [])
    read("flush-accepted.read", 6, [(DATA, 512)])
    return d.steps

def riscv_virtio_blk_layouts():
    d = Driver()
    d.start(VERSION_1, [0])

    def request(name, kind, chain, status):
        blk_header(d, HEADERS, kind, 2)
        d.add("m8", status, 0xff)
        d.offer(0, chain)
        d.returned(name, 0)
        d.add("mr8", f"{name}.status", status)

    def read(name, chain, data, status=HEADERS + 16):
        for off, n in data:
            d.add("fill", off, n + 1, 0xa0)
        request(name, BLK_IN, chain, status)
        for i, (off, n) in enumerate(data):
            d.add("hash", f"{name}.data{i}", off, n)

    header, status = (HEADERS, 16, 0), (HEADERS + 16, 1, F_WRITE)
    d.note("Written and read back with a descriptor each for the header, the data and", "the status.")
    d.add("fill", DATA, 512, 1)
    d.add("hash", "sector", DATA, 512)
    request("write", BLK_OUT, [header, (DATA, 512, 0), status], HEADERS + 16)
    read("read", [header, (DATA, 512, F_WRITE), status], [(DATA, 512)])
    d.note("Data in pieces that are no whole sectors.")
    pieces = [(DATA, 100), (DATA + 0x200, 400), (DATA + 0x400, 12)]
    read("pieces", [header] + [(off, n, F_WRITE) for off, n in pieces] + [status], pieces)
    d.note("The status right behind the data, in the same descriptor.")
    read("data-status", [header, (DATA, 513, F_WRITE)], [(DATA, 512)], DATA + 512)
    d.note("The data to write right behind the header, in the same descriptor.")
    d.add("fill", HEADERS + 16, 512, 2)
    d.add("hash", "sector.new", HEADERS + 16, 512)
    blk_header(d, HEADERS, BLK_OUT, 2)
    d.add("m8", HEADERS + 16, 2 * 31)
    d.add("m8", DATA, 0xff)
    d.offer(0, [(HEADERS, 16 + 512, 0), (DATA, 1, F_WRITE)])
    d.returned("header-data", 0)
    d.add("mr8", "header-data.status", DATA)
    read("header-data.read", [header, (DATA, 512, F_WRITE), status], [(DATA, 512)])
    d.note("The header in two descriptors.")
    read("split-header", [(HEADERS, 8, 0), (HEADERS + 8, 8, 0), (DATA, 512, F_WRITE), status], [(DATA, 512)])
    return d.steps

# virtio-console

CONSOLE_RX, CONSOLE_TX = 0, 1
F_EVENT_IDX = 1 << 29

def riscv_virtio_console():
    d = Driver()
    d.identify([0, 1, 2, 3, 63, 64], 3)
    text, room = BUFFERS, BUFFERS + 0x1000

    def transmit(name, *pieces):
        chain, off = [], text
        for piece in pieces:
            d.add("text", off, piece)
            chain.append((off, len(piece), 0))
            off += 0x100
        d.offer(CONSOLE_TX, chain)
        d.returned(name, CONSOLE_TX)

    def receive(name, *lengths):
        d.add("fill", room, 0x100, 7)
        d.offer(CONSOLE_RX, [(room + 0x20 * i, n, F_WRITE) for i, n in enumerate(lengths)])
        d.returned(name, CONSOLE_RX)
        for i in range(len(lengths)):
            d.add("hash", f"{name}.data{i}", room + 0x20 * i, 0x20)

    d.start(VERSION_1, [CONSOLE_RX, CONSOLE_TX])
    d.note("Output in one buffer and in two.")
    transmit("transmit", "one buffer\n")
    d.interrupt("transmit")
    transmit("transmit-two", "two ", "buffers\n")
    d.interrupt("transmit-two")
    d.note("The input is `hello, world` and a new line, which is there from the start:", "it fills the buffers as the driver offers them.")
    receive("receive", 2)
    d.interrupt("receive")
    receive("receive-two", 3, 4)
    d.interrupt("receive-two")
    receive("receive-rest", 16)
    d.interrupt("receive-rest")
    d.note("No more input: the buffer stays available.")
    d.offer(CONSOLE_RX, [(room, 16, F_WRITE)])
    d.add("settle")
    d.add("mr16", "no-input.used-idx", 0x1000 * CONSOLE_RX + USED + 2)
    d.interrupt("no-input")
    d.note("The emergency write; nothing of it can be read back.")
    d.set(0x108, ord("!"))
    d.reg("emergency", 0x108)
    d.set(0x108, 0)
    d.set(0x108, ord("?"), 1)
    d.set(0x108, 0x0a00 + ord("\n"))
    d.reg("emergency.again", 0x108)
    d.reg("emergency.config-generation", 0x0fc)
    d.interrupt("emergency")
    d.note("A reset, then the event index (VIRTIO_RING_F_EVENT_IDX): the device says", "which buffer it waits for, the driver after which one it wants an interrupt.")
    d.set(0x070, 0)
    d.reg("reset.queue1.ready", 0x044)
    d.start(VERSION_1 | F_EVENT_IDX, [CONSOLE_RX, CONSOLE_TX])
    rings = 0x1000 * CONSOLE_TX
    for i, event in enumerate([0, 2, 2, 2, 4]):
        d.add("m16", rings + AVAIL + 4 + 2 * QUEUE_SIZE, event)
        transmit(f"event{i}", f"event {i}\n")
        d.add("mr16", f"event{i}.avail-event", rings + USED + 4 + 8 * QUEUE_SIZE)
        d.interrupt(f"event{i}")
    return d.steps

# virtio-net

NET_RX, NET_TX, NET_CTRL = 0, 1, 2
F_MRG_RXBUF, F_CTRL_VQ, F_CTRL_RX = 1 << 15, 1 << 17, 1 << 18
F_CTRL_RX_EXTRA, F_CTRL_MAC_ADDR = 1 << 20, 1 << 23
CTRL_RX, CTRL_MAC, CTRL_VLAN, CTRL_ANNOUNCE, CTRL_MQ, CTRL_OFFLOADS = 0, 1, 2, 3, 4, 5
OWN, NEW = [0x52, 0x54, 0, 0x12, 0x34, 0x56], [0x52, 0x54, 0, 0xab, 0xcd, 0xef]
OTHER, STRANGER, BROADCAST = [0x52, 0x54, 0, 0, 0, 9], [0x52, 0x54, 0, 0, 0, 10], [0xff] * 6
MULTICAST, MULTICAST_2 = [1, 0, 0x5e, 0, 0, 1], [1, 0, 0x5e, 0, 0, 2]
SEND, RECEIVE, COMMAND, ACK = BUFFERS, BUFFERS + 0x1000, BUFFERS + 0x2000, BUFFERS + 0x2800

def riscv_virtio_net():
    d = Driver()
    d.identify([0, 1, 2, 3], 6)

    def put(off, data):
        for i, byte in enumerate(data):
            d.add("m8", off + i, byte)

    def transmit(name, dest, length=60, seed=1, vlan=None, pieces=1, header=12):
        """Transmits a frame behind an empty header."""
        d.add("fill", SEND, header, None)
        d.add("fill", SEND + header, length, seed)
        put(SEND + header, dest)
        put(SEND + header + 12, [0x88, 0xb5] if vlan is None else [0x81, 0, vlan >> 8, vlan & 0xff])
        if pieces == 1:
            d.offer(NET_TX, [(SEND, header + length, 0)])
        else:
            d.offer(NET_TX, [(SEND, header, 0), (SEND + header, length, 0)])
        d.returned(name, NET_TX)

    def room(pieces=1, header=12):
        d.add("fill", RECEIVE, 0x40, 9)
        if pieces == 1:
            d.offer(NET_RX, [(RECEIVE, 1526, F_WRITE)])
        else:
            d.offer(NET_RX, [(RECEIVE, header, F_WRITE), (RECEIVE + header, 1514, F_WRITE)])

    def received(name, length=60, header=12, mergeable=False):
        d.returned(name, NET_RX)
        # `num_buffers`, the last field, is compared where QEMU writes it.
        for i in range(0, header if mergeable else 10, 2):
            d.add("mr16", f"{name}.header.{i:02x}", RECEIVE + i)
        d.add("hash", f"{name}.frame", RECEIVE + header, length)

    def loop(name, dest, length=60, seed=1, pieces=1, header=12, mergeable=False):
        """A frame that comes back into the buffer that waits for it."""
        room(pieces, header)
        transmit(f"{name}.sent", dest, length, seed, None, pieces, header)
        d.add("hash", f"{name}.sent.frame", SEND + header, length)
        received(name, length, header, mergeable)
        d.interrupt(name)

    d.start(VERSION_1, [NET_RX, NET_TX])
    d.note("Every frame the driver transmits comes back: of 60 bytes, the shortest", "and the longest; in one buffer and in two.")
    loop("frame", BROADCAST)
    loop("shortest", OTHER, length=14, pieces=2)
    loop("longest", OWN, length=1514, seed=2)
    d.note("No room: two frames wait, and arrive in order.")
    transmit("early", OWN, seed=5)
    transmit("early-too", OWN, seed=6, length=61)
    d.add("settle")
    d.add("mr16", "no-room.used-idx", USED + 2)
    room()
    received("waited")
    room()
    received("waited-too", 61)
    d.interrupt("waited")
    d.note("With VIRTIO_NET_F_MRG_RXBUF the header says in how many buffers: one.")
    d.start(VERSION_1 | F_MRG_RXBUF, [NET_RX, NET_TX])
    loop("mergeable", BROADCAST, mergeable=True)
    d.note("Without VIRTIO_F_VERSION_1 the header is 2 bytes shorter.")
    d.start(0, [NET_RX, NET_TX])
    d.reg("short-header.status", 0x070)
    loop("short-header", BROADCAST, header=10)

    def command(name, kind, number, data, fill=0):
        """A command on the control queue: the header and `data`, with `fill`
        more bytes; then its status."""
        put(COMMAND, [kind, number] + data)
        if fill:
            d.add("fill", COMMAND + 2 + len(data), fill, 6)
        d.add("m8", ACK, 0xff)
        d.offer(NET_CTRL, [(COMMAND, 2 + len(data) + fill, 0), (ACK, 1, F_WRITE)])
        d.returned(name, NET_CTRL)
        d.add("mr8", f"{name}.status", ACK)

    def try_frame(name, dest, vlan=None):
        """How many frames have been received once this one could have been."""
        transmit(name, dest, vlan=vlan)
        d.add("settle")
        d.add("mr16", f"{name}.received", USED + 2)

    def start_filter():
        d.start(VERSION_1 | F_CTRL_VQ | F_CTRL_RX | F_CTRL_RX_EXTRA | F_CTRL_MAC_ADDR, [NET_RX, NET_TX, NET_CTRL])
        for i in range(QUEUE_SIZE):
            d.offer(NET_RX, [(RECEIVE + 0x80 * i, 0x80, F_WRITE)], notify=i == QUEUE_SIZE - 1)

    d.note("The control queue, and what the receive filter lets through.")
    start_filter()
    try_frame("promiscuous", OTHER)
    command("promiscuous-off", CTRL_RX, 0, [0])
    d.interrupt("promiscuous-off")
    try_frame("broadcast", BROADCAST)
    try_frame("own", OWN)
    try_frame("other", OTHER)
    try_frame("multicast", MULTICAST)
    command("mac-table", CTRL_MAC, 0, [1, 0, 0, 0] + OTHER + [1, 0, 0, 0] + MULTICAST)
    try_frame("table.other", OTHER)
    try_frame("table.multicast", MULTICAST)
    try_frame("table.multicast-2", MULTICAST_2)
    for name, number, frames in [
            ("all-multicast", 1, [("multicast-2", MULTICAST_2)]),
            ("all-unicast", 2, [("stranger", STRANGER)]),
            ("no-multicast", 3, [("multicast", MULTICAST), ("broadcast", BROADCAST)]),
            ("no-unicast", 4, [("own", OWN)]),
            ("no-broadcast", 5, [("broadcast", BROADCAST)])]:
        command(name, CTRL_RX, number, [1])
        for frame, dest in frames:
            try_frame(f"{name}.{frame}", dest)
        command(f"{name}-off", CTRL_RX, number, [0])
    command("mac-address", CTRL_MAC, 1, NEW)
    d.reg("mac-address.config.00", 0x100)
    d.reg("mac-address.config.04", 0x104)
    try_frame("mac-address.new", NEW)
    try_frame("mac-address.old", OWN)
    command("vlan-delete", CTRL_VLAN, 1, [5, 0])
    try_frame("vlan-delete.5", NEW, vlan=5)
    try_frame("vlan-delete.6", NEW, vlan=6)
    command("vlan-add", CTRL_VLAN, 0, [5, 0])
    try_frame("vlan-add.5", NEW, vlan=5)
    d.note("Commands that fail, and leave the filter as it is.")
    command("rx-no-data", CTRL_RX, 0, [])
    command("rx-unknown", CTRL_RX, 6, [1])
    command("mac-short", CTRL_MAC, 1, OWN[:5])
    command("mac-long", CTRL_MAC, 1, OWN + [0])
    command("table-short", CTRL_MAC, 0, [2, 0, 0, 0] + STRANGER)
    command("table-no-multicast", CTRL_MAC, 0, [1, 0, 0, 0] + STRANGER)
    command("table-more", CTRL_MAC, 0, [0] * 8 + [1])
    command("mac-unknown", CTRL_MAC, 2, OWN)
    command("vlan-too-high", CTRL_VLAN, 1, [0, 0x10])
    command("vlan-short", CTRL_VLAN, 1, [5])
    command("vlan-unknown", CTRL_VLAN, 2, [5, 0])
    command("announce", CTRL_ANNOUNCE, 0, [])
    command("queue-pairs", CTRL_MQ, 0, [1, 0])
    command("offloads", CTRL_OFFLOADS, 0, [0] * 8)
    command("unknown", 9, 0, [1])
    d.reg("failed.config.00", 0x100)
    try_frame("failed.other", OTHER)
    try_frame("failed.stranger", STRANGER)
    d.note("More unicast addresses than the table holds (64): any passes.")
    command("table-full", CTRL_MAC, 0, [65, 0, 0, 0], fill=65 * 6)
    command("table-overflow", CTRL_MAC, 0, [65, 0, 0, 0] + [0] * (65 * 6) + [0] * 4)
    try_frame("table-overflow.stranger", STRANGER)
    d.note("A reset: the address is the first one again, and all frames pass; the", "table of VLANs is asked for with a VLAN deleted before the reset.")
    command("vlan-delete-7", CTRL_VLAN, 1, [7, 0])
    d.set(0x070, 0)
    d.reg("reset.config.00", 0x100)
    d.reg("reset.config.04", 0x104)
    start_filter()
    try_frame("reset.other", OTHER)
    command("reset.promiscuous-off", CTRL_RX, 0, [0])
    try_frame("reset.other-again", OTHER)
    try_frame("reset.vlan-7", OWN, vlan=7)
    return d.steps

BLK_ARGS = ("-drive if=none,id=d0,driver=null-co,size=4096,read-zeroes=on,snapshot=on"
            " -device virtio-blk-device,drive=d0")

DEVICES = {
    "riscv-virtio-blk": (
        "A virtio block device on the MMIO transport of QEMU's RISC-V `virt` machine:\n"
        "what a driver finds of it, and requests that read and write a disk of 8\n"
        "sectors, that fail, and that a device may not know.",
        "qemu-ref-riscv-blk.toml", riscv_virtio_blk,
        QEMU_MMIO + BLK_ARGS),
    "riscv-virtio-blk-layouts": (
        "Requests to a virtio block device that a driver spreads over descriptors in\n"
        "other ways than most do. The device may not depend on the framing (VIRTIO\n"
        "1.3, 2.7.4.1).",
        "qemu-ref-riscv-blk.toml", riscv_virtio_blk_layouts, QEMU_MMIO + BLK_ARGS),
    "riscv-virtio-console": (
        "A virtio console on the MMIO transport of QEMU's RISC-V `virt` machine:\n"
        "what a driver finds of it, output, input, the emergency write, and the\n"
        "event index.",
        "qemu-ref-riscv-console.toml", riscv_virtio_console,
        QEMU_MMIO + "-chardev stdio,id=c0,signal=off -device virtio-serial-device -device virtconsole,chardev=c0"),
    "riscv-virtio-net": (
        "A virtio network device on the MMIO transport of QEMU's RISC-V `virt`\n"
        "machine, whose network is a wire back to itself: what a driver finds of it,\n"
        "frames that it transmits and receives, and the receive filter that the\n"
        "control queue sets.",
        "qemu-ref-riscv-net.toml", riscv_virtio_net,
        QEMU_MMIO + "-netdev dgram,id=n0,local.type=inet,local.host=127.0.0.1,local.port=17755,"
        "remote.type=inet,remote.host=127.0.0.1,remote.port=17755 -device virtio-net-device,netdev=n0"),
}

PRINTS = ("rd32", "rd16", "rd8", "rdmask", "mr32", "mr16", "mr8", "hash")

def c_step(step):
    kind, args = step[0], step[1:]
    if kind == "#":
        return f"/* {args[0]} */"
    if kind in ("wr32", "wr16", "wr8"):
        return f"{kind}({args[0]:#x}u, {args[1]:#x}u);"
    if kind in ("rd32", "rd16", "rd8"):
        return f'line("{args[0]}", {kind}({args[1]:#x}u));'
    if kind == "rdmask":
        return f'line("{args[0]}", rd32({args[1]:#x}u) & {args[2]:#x}u);'
    if kind == "m64":
        return f"m64({args[0]:#x}, {args[1]:#x}ul);"
    if kind in ("m32", "m16", "m8"):
        return f"{kind}({args[0]:#x}, {args[1]:#x}u);"
    if kind in ("mr32", "mr16", "mr8"):
        return f'line("{args[0]}", {kind}({args[1]:#x}));'
    if kind == "hash":
        return f'line("{args[0]}", hash({args[1]:#x}, {args[2]}));'
    if kind == "text":
        return f"text({args[0]:#x}, {json.dumps(args[1])});"
    if kind == "fill":
        return f"zero({args[0]:#x}, {args[1]});" if args[2] is None else f"fill({args[0]:#x}, {args[1]}, {args[2]:#x});"
    return f"{kind}({', '.join(f'{arg:#x}' for arg in args)});"

def rust_step(step):
    kind, args = step[0], step[1:]
    if kind == "#":
        return f"// {args[0]}"
    if kind in ("wr32", "wr16", "wr8"):
        return f"{kind}({args[0]:#x}, {args[1]:#x});"
    if kind == "rdmask":
        return f'line("{args[0]}", rd32({args[1]:#x}) & {args[2]:#x});'
    if kind in ("rd32", "mr32"):
        return f'line("{args[0]}", {kind}({args[1]:#x}));'
    if kind in ("rd16", "rd8", "mr16", "mr8"):
        return f'line("{args[0]}", {kind}({args[1]:#x}).into());'
    return c_step(step).replace("ul)", ")").replace("u)", ")")

def c_guest(name, doc, steps):
    out = ["/* Generated by dev/qemu-reference/gen_queues.py; edit the script there.\n *"]
    out += [f" * {l}".rstrip() for l in doc.split("\n")]
    out += [" */", '#include "guest_queues.h"', "", "void main(void) {"]
    out += ["    " + c_step(step) for step in steps]
    out += ["    finish();", "}", ""]
    return "\n".join(out)

def rust_test(name, doc, toml, steps):
    out = [f"//@compile-flags: -Zkmiri-toml=dev/test_utils/{toml} -Zmiri-permissive-provenance",
           "// Generated by dev/qemu-reference/gen_queues.py; edit the script there.", ""]
    out += [f"//! {l}".rstrip() for l in doc.split("\n")]
    out += ["//!",
            f"//! The same steps as `dev/qemu-reference/{name}/{name}_guest.c` takes on QEMU;",
            "//! the expected output is what that guest printed there.", "",
            '#[path = "../../../dev/test_utils/qemu_ref_queues.rs"]', "mod qemu_ref_queues;", "",
            "use qemu_ref_queues::*;", "", "fn main() {", "    init();"]
    out += ["    " + rust_step(step) for step in steps]
    out += ['    eprintln!("done");', "}", ""]
    return "\n".join(out)

def main():
    kmiri = sys.argv[1]
    for name, (doc, toml, script, qemu_args) in DEVICES.items():
        steps = script()
        os.makedirs(f"{kmiri}/dev/qemu-reference/{name}", exist_ok=True)
        open(f"{kmiri}/dev/qemu-reference/{name}/qemu-args", "w", newline="\n").write(qemu_args + "\n")
        open(f"{kmiri}/dev/qemu-reference/{name}/{name}_guest.c", "w", newline="\n").write(c_guest(name, doc, steps))
        open(f"{kmiri}/tests/pass/kmiri/qemu-ref-{name}.rs", "w", newline="\n").write(rust_test(name, doc, toml, steps))
        print(name, len([s for s in steps if s[0] in PRINTS]), "observations")

if __name__ == "__main__":
    main()
