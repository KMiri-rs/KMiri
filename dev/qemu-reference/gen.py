#!/usr/bin/env python3
"""Writes, for each device script below, the bare-metal guest that makes the
script's accesses on QEMU and the KMiri test that makes the same ones.

    dev/qemu-reference/gen.py KMIRI_DIR

A script is a list of steps: a write to a port or to memory, or a read that is
printed as `name=<hex>`. The guest (`dev/qemu-reference/NAME/NAME_guest.c`,
run by `common/run.sh NAME`) prints on QEMU's debug console; the test
(`tests/pass/kmiri/qemu-ref-NAME.rs`) prints on standard error, and its
expected output (`.stderr`) is what the guest printed on QEMU. Both come from
the same steps, so they cannot differ in what they access.
"""
import os, sys

# Steps:
#   ("#", text)                      a comment
#   ("outb", port, value)
#   ("inb", name, port)              prints name
#   ("outl", port, value)
#   ("inl", name, port)              prints name
#   ("wr32", addr, value)            also wr16 and wr8
#   ("rd32", name, addr)             prints name; also rd16 and rd8
#   ("touch", addr)                  a plain load of a byte of memory, as a
#                                    kernel that looks at what a flash holds
#                                    makes; nothing is printed
#   ("ioapic_w", reg, value)         the I/O APIC's register `reg`, through
#   ("ioapic_r", name, reg)          IOREGSEL and IOWIN; the read prints name
#   ("drain", name, max)             i8042: while the status (port 0x64) has
#                                    "output buffer full", prints the status as
#                                    name.status and the byte (port 0x60) as
#                                    name, at most `max` bytes; then the status
#                                    as name.end
COM1 = 0x3f8

def uart16550():
    r = lambda name, n: ("inb", name, COM1 + n)
    w = lambda n, v: ("outb", COM1 + n, v)
    return [
        ("#", "As the firmware leaves it."),
        r("ier", 1), r("iir", 2), r("lcr", 3), r("mcr", 4), r("lsr", 5), r("msr", 6),
        ("#", "The scratch register keeps what is written."),
        w(7, 0x5a), r("scr", 7),
        ("#", "The divisor latch, behind LCR bit 7."),
        w(3, 0x80), w(0, 0x03), w(1, 0x00), r("dll", 0), r("dlm", 1),
        w(3, 0x03), r("lcr.8n1", 3), r("ier.after-latch", 1),
        ("#", "IER keeps its low four bits."),
        w(1, 0xff), r("ier.ff", 1), w(1, 0x00),
        ("#", "The transmitter is empty: enabling its interrupt raises it; reading IIR"),
        ("#", "takes it back; writing a byte raises it again."),
        w(1, 0x02), r("iir.thre-on", 2), r("iir.thre-read-again", 2),
        w(0, ord("A")), r("iir.after-write", 2), r("iir.after-write-again", 2), r("lsr.after-write", 5),
        w(1, 0x00), r("iir.thre-off", 2),
        ("#", "Disabled and enabled again with nothing written in between."),
        w(1, 0x02), r("iir.thre-on-again", 2), w(1, 0x00),
        ("#", "The receive interrupt with nothing received."),
        w(1, 0x01), r("iir.rda-on-empty", 2), r("lsr.empty", 5), r("rbr.empty", 0), w(1, 0x00),
        ("#", "FIFO control: IIR tells whether the FIFOs are on."),
        w(2, 0x01), r("iir.fifo-on", 2), w(2, 0xc7), r("iir.fifo-trigger-14", 2),
        w(2, 0x00), r("iir.fifo-off", 2),
        ("#", "Modem control keeps its low five bits; loopback feeds the transmitter to"),
        ("#", "the receiver and the modem control outputs to the status inputs."),
        w(4, 0xff), r("mcr.ff", 4),
        w(4, 0x10), r("msr.loop", 6),
        w(0, ord("Z")), r("lsr.loop", 5), r("rbr.loop", 0), r("lsr.loop-read", 5),
        w(4, 0x1f), r("msr.loop-all", 6),
        w(4, 0x00), r("msr.loop-off", 6),
        ("#", "The line control register keeps all its bits."),
        w(3, 0x7f), r("lcr.7f", 3), w(3, 0x03),
    ]

def i8042():
    cmd = lambda c: ("outb", 0x64, c)
    snd = lambda b: ("outb", 0x60, b)
    d = lambda name, n=8: ("drain", name, n)
    mouse = lambda b: [cmd(0xd4), snd(b)]
    return [
        ("#", "As the firmware leaves it."),
        ("inb", "status", 0x64), ("inb", "data.idle", 0x60),
        cmd(0x20), d("mode"),
        ("#", "Controller commands."),
        cmd(0xaa), d("self-test"), cmd(0x20), d("mode.after-self-test"),
        cmd(0xab), d("kbd-interface-test"), cmd(0xa9), d("mouse-interface-test"),
        cmd(0xc0), d("input-port"), cmd(0xd0), d("output-port"),
        ("#", "Mode byte: no interrupts, translation, mouse interface off."),
        cmd(0x60), snd(0x60), cmd(0x20), d("mode.60"),
        ("#", "Keyboard commands."),
        snd(0xee), d("kbd.echo"),
        snd(0xf2), d("kbd.id"),
        snd(0xff), d("kbd.reset"),
        snd(0xf5), d("kbd.scan-off"), snd(0xf4), d("kbd.scan-on"),
        snd(0xed), d("kbd.led"), snd(0x07), d("kbd.led-arg"),
        snd(0xf0), d("kbd.scan-set"), snd(0x00), d("kbd.scan-set-get"),
        snd(0xf3), d("kbd.rate"), snd(0x20), d("kbd.rate-arg"),
        snd(0x01), d("kbd.unknown"),
        ("#", "The keyboard interface off and on."),
        cmd(0xad), cmd(0x20), d("mode.kbd-off"), cmd(0xae), cmd(0x20), d("mode.kbd-on"),
        ("#", "The mouse."),
        cmd(0xa8), cmd(0x20), d("mode.mouse-on"),
        *mouse(0xff), d("mouse.reset"),
        *mouse(0xf2), d("mouse.id"),
        *mouse(0xe9), d("mouse.status"),
        *mouse(0xe8), d("mouse.resolution"), *mouse(0x03), d("mouse.resolution-arg"),
        *mouse(0xf3), d("mouse.rate"), *mouse(200), d("mouse.rate-200"),
        *mouse(0xf3), d("mouse.rate"), *mouse(100), d("mouse.rate-100"),
        *mouse(0xf3), d("mouse.rate"), *mouse(80), d("mouse.rate-80"),
        *mouse(0xf2), d("mouse.id-wheel"),
        *mouse(0xeb), d("mouse.poll"),
        *mouse(0xf4), d("mouse.enable"), *mouse(0xf5), d("mouse.disable"),
        *mouse(0x01), d("mouse.unknown"),
        ("#", "A byte put in the output buffer as from the keyboard, as from the mouse."),
        cmd(0xd2), snd(0x77), d("as-kbd"), cmd(0xd3), snd(0x88), d("as-mouse"),
        cmd(0xa7), cmd(0x20), d("mode.mouse-off"),
        ("#", "The output port: A20 on, no reset."),
        cmd(0xd1), snd(0x03), cmd(0xd0), d("output-port.03"),
        ("#", "Back to the firmware's mode byte."),
        cmd(0x60), snd(0x61), cmd(0x20), d("mode.61"),
    ]

IOAPIC = 0xfec00000
LAPIC = 0xfee00000
HPET = 0xfed00000

def ioapic():
    r = lambda name, reg: ("ioapic_r", name, reg)
    w = lambda reg, v: ("ioapic_w", reg, v)
    rte = lambda name, pin: [r(f"{name}.low", 0x10 + 2 * pin), r(f"{name}.high", 0x11 + 2 * pin)]
    return [
        ("#", "The ID, the version (0x20, 24 pins) and the arbitration ID."),
        r("id", 0), r("version", 1), r("arbitration", 2),
        ("#", "Every pin starts masked."),
        *rte("pin0", 0), *rte("pin2", 2), *rte("pin23", 23),
        ("#", "IOREGSEL reads back the register number."),
        ("wr32", IOAPIC, 0x12), ("rd32", "ioregsel", IOAPIC),
        ("#", "An entry keeps what is written, but for its read-only bits (pin 5 stays"),
        ("#", "masked throughout)."),
        w(0x1a, 0xffffffff), w(0x1b, 0xffffffff), *rte("pin5.ones", 5),
        w(0x1a, 0x00010000), w(0x1b, 0x00000000), *rte("pin5.masked", 5),
        w(0x1a, 0x00010831), w(0x1b, 0x01000000), *rte("pin5.logical-to-1", 5),
        w(0x1a, 0x00010000), w(0x1b, 0x00000000),
        ("#", "The ID can be written; the version cannot."),
        w(0, 0x0f000000), r("id.written", 0), w(0, 0x00000000), r("id.zero", 0),
        w(1, 0xffffffff), r("version.written", 1),
        w(2, 0xffffffff), r("arbitration.written", 2),
        ("#", "Register numbers past the last entry, and other offsets of the window."),
        r("reg.40", 0x40), r("reg.ff", 0xff),
        ("rd32", "offset.20", IOAPIC + 0x20), ("rd32", "offset.40", IOAPIC + 0x40),
    ]

def lapic():
    r = lambda name, off: ("rd32", name, LAPIC + off)
    w = lambda off, v: ("wr32", LAPIC + off, v)
    return [
        ("#", "As the firmware leaves the boot CPU's local APIC."),
        r("id", 0x20), r("version", 0x30), r("tpr", 0x80), r("ppr", 0xa0),
        r("ldr", 0xd0), r("dfr", 0xe0), r("svr", 0xf0), r("esr", 0x280),
        r("icr.low", 0x300), r("icr.high", 0x310),
        r("lvt.timer", 0x320), r("lvt.thermal", 0x330), r("lvt.perf", 0x340),
        r("lvt.lint0", 0x350), r("lvt.lint1", 0x360), r("lvt.error", 0x370),
        r("timer.initial", 0x380), r("timer.current", 0x390), r("timer.divide", 0x3e0),
        ("#", "Registers that read 0 while nothing is in service or pending, and"),
        ("#", "registers that take no write: none of this is an error."),
        r("apr", 0x90), r("eoi", 0xb0), r("isr0", 0x100), r("isr7", 0x170), r("tmr0", 0x180),
        r("tmr7", 0x1f0), r("irr0", 0x200), r("irr7", 0x270),
        w(0x90, 5), w(0xa0, 5), w(0x100, 1), w(0x180, 1), w(0x200, 1), w(0x390, 5),
        r("esr.after-these", 0x280),
        ("#", "The spurious interrupt vector register: enabled, vector 0xff."),
        w(0xf0, 0x1ff), r("svr.1ff", 0xf0),
        ("#", "Task priority, logical destination and destination format."),
        w(0x80, 0x20), r("tpr.20", 0x80), r("ppr.tpr-20", 0xa0), w(0x80, 0), r("tpr.0", 0x80),
        w(0xd0, 0x12000000), r("ldr.12", 0xd0), w(0xd0, 0xffffffff), r("ldr.ones", 0xd0),
        w(0xe0, 0x0fffffff), r("dfr.cluster", 0xe0), w(0xe0, 0xffffffff), r("dfr.flat", 0xe0),
        ("#", "The timer's entry (masked) and its divide configuration; it stays stopped."),
        w(0x320, 0x00030040), r("lvt.timer.masked-periodic", 0x320),
        w(0x320, 0x00010000), r("lvt.timer.masked", 0x320),
        w(0x3e0, 0x0000000b), r("timer.divide.b", 0x3e0),
        w(0x3e0, 0xffffffff), r("timer.divide.ones", 0x3e0),
        w(0x3e0, 0x00000003), r("timer.divide.3", 0x3e0),
        r("timer.current.stopped", 0x390),
        ("#", "The other entries of the local vector table, masked."),
        w(0x370, 0x000100fe), r("lvt.error.written", 0x370),
        w(0x340, 0x000104fd), r("lvt.perf.written", 0x340),
        w(0x330, 0x000100fc), r("lvt.thermal.written", 0x330),
        ("#", "The high half of the interrupt command."),
        w(0x310, 0x03000000), r("icr.high.written", 0x310), w(0x310, 0),
        ("#", "Offset 0x2f0 (the CMCI entry of newer APICs) is no register of this one:"),
        ("#", "the access is an error, which the error status register keeps."),
        r("offset.2f0", 0x2f0),
        r("esr.after-2f0-read", 0x280), w(0x280, 0), r("esr.written", 0x280), r("esr.again", 0x280),
        w(0x2f0, 0x000100f0), r("offset.2f0.written", 0x2f0), r("esr.after-2f0-write", 0x280),
        r("offset.00", 0x00), r("offset.40", 0x40), r("offset.3f0", 0x3f0),
        r("esr.after-reserved-reads", 0x280),
        w(0x3f0, 1), r("esr.after-reserved-write", 0x280),
        ("#", "The version cannot be written."),
        w(0x30, 0xffffffff), r("version.written", 0x30), r("esr.after-version-write", 0x280),
    ]

def hpet():
    r = lambda name, off: ("rd32", name, HPET + off)
    w = lambda off, v: ("wr32", HPET + off, v)
    timer = lambda n: [r(f"timer{n}.config.low", 0x100 + 0x20 * n), r(f"timer{n}.config.high", 0x104 + 0x20 * n),
                       r(f"timer{n}.comparator.low", 0x108 + 0x20 * n), r(f"timer{n}.comparator.high", 0x10c + 0x20 * n)]
    return [
        ("#", "The capabilities: revision, three timers, a 64-bit counter, legacy routing,"),
        ("#", "the vendor, and the period of the counter in femtoseconds."),
        r("capabilities.low", 0x000), r("capabilities.high", 0x004),
        ("#", "Disabled, as the firmware leaves it: the counter stands still."),
        r("config.low", 0x010), r("config.high", 0x014), r("status", 0x020),
        r("counter.low", 0x0f0), r("counter.high", 0x0f4),
        *timer(0), *timer(1), *timer(2), *timer(3),
        ("#", "While it is disabled the counter can be written."),
        w(0x0f0, 0x12345678), w(0x0f4, 0x9), r("counter.low.written", 0x0f0), r("counter.high.written", 0x0f4),
        w(0x0f0, 0), w(0x0f4, 0),
        ("#", "The configuration keeps the legacy routing bit; the other bits but the"),
        ("#", "enable bit (left clear here) cannot be written."),
        w(0x010, 0xfffffffe), r("config.low.ones", 0x010), w(0x010, 0), r("config.low.zero", 0x010),
        ("#", "A timer's configuration keeps its writable bits; the comparator of a"),
        ("#", "one-shot timer keeps what is written."),
        w(0x100, 0xffffffff), r("timer0.config.ones", 0x100), w(0x100, 0), r("timer0.config.zero", 0x100),
        w(0x108, 0x11223344), w(0x10c, 0x55667788),
        r("timer0.comparator.low.written", 0x108), r("timer0.comparator.high.written", 0x10c),
        ("#", "A periodic timer: with \"value set\" the first write is the comparator; the"),
        ("#", "next one is the period, which the comparator register does not show."),
        w(0x100, 0x48), w(0x108, 0x1000), w(0x10c, 0), r("timer0.periodic.config", 0x100),
        r("timer0.periodic.comparator", 0x108),
        w(0x108, 0x2000), r("timer0.periodic.comparator.after-period", 0x108),
        w(0x100, 0), r("timer0.config.one-shot-again", 0x100),
        ("#", "The interrupt status is cleared by writing ones; nothing is set here."),
        w(0x020, 0xffffffff), r("status.written", 0x020),
        ("#", "Offsets between the registers."),
        r("offset.008", 0x008), r("offset.018", 0x018), r("offset.0f8", 0x0f8), r("offset.110", 0x110),
    ]

ECAM = 0xb0000000
BAR1 = 0xfebd0000
BAR4 = 0xfe000000

def pci_virtio_rng():
    cfg = lambda off: ECAM + (9 << 15) + off
    host = lambda off: ECAM + off
    common = lambda off: BAR4 + off
    steps = [
        ("#", "The host bridge, and a slot with nothing in it."),
        ("rd32", "host.id", host(0x00)), ("rd32", "host.class", host(0x08)),
        ("rd32", "host.header", host(0x0c)), ("rd32", "host.subsystem", host(0x2c)),
        ("rd32", "empty-slot.id", ECAM + (3 << 15)),
        ("#", "The virtio entropy device in slot 9: its header."),
        ("rd32", "id", cfg(0x00)), ("rd16", "status", cfg(0x06)), ("rd32", "class", cfg(0x08)),
        ("rd32", "header", cfg(0x0c)), ("rd32", "subsystem", cfg(0x2c)),
        ("rd8", "capabilities", cfg(0x34)), ("rd8", "interrupt-pin", cfg(0x3d)),
        ("#", "With its memory off, each BAR tells its size and kind when all ones are"),
        ("#", "written; then the BARs get addresses."),
        ("wr16", cfg(0x04), 0),
    ]
    for bar in range(6):
        steps += [("wr32", cfg(0x10 + 4 * bar), 0xffffffff), ("rd32", f"bar{bar}.ones", cfg(0x10 + 4 * bar))]
    for bar in range(6):
        steps += [("wr32", cfg(0x10 + 4 * bar), {1: BAR1, 4: BAR4}.get(bar, 0))]
    for bar in range(6):
        steps += [("rd32", f"bar{bar}", cfg(0x10 + 4 * bar))]
    steps += [
        ("#", "The command register keeps the bits that mean something to the device."),
        ("wr16", cfg(0x04), 0xffff), ("rd16", "command.ones", cfg(0x04)),
        ("wr16", cfg(0x04), 0x0006), ("rd16", "command.memory-master", cfg(0x04)),
        ("#", "The capabilities: every word from 0x40 on."),
    ]
    steps += [("rd32", f"config.{off:02x}", cfg(off)) for off in range(0x40, 0x100, 4)]
    steps += [
        ("#", "The common configuration (BAR 4): the features by word, the queues."),
        ("wr32", common(0x00), 0), ("rd32", "features.0", common(0x04)),
        ("wr32", common(0x00), 1), ("rd32", "features.1", common(0x04)),
        ("wr32", common(0x00), 2), ("rd32", "features.2", common(0x04)),
        ("rd16", "msix-config", common(0x10)), ("rd16", "queues", common(0x12)),
        ("rd8", "device-status", common(0x14)), ("rd8", "config-generation", common(0x15)),
        ("wr16", common(0x16), 0), ("rd16", "queue0.size", common(0x18)),
        ("rd16", "queue0.msix", common(0x1a)), ("rd16", "queue0.enable", common(0x1c)),
        ("rd16", "queue0.notify-off", common(0x1e)),
        ("wr16", common(0x16), 1), ("rd16", "queue1.size", common(0x18)),
        ("rd16", "queue1.enable", common(0x1c)),
        ("#", "The interrupt status, and the MSI-X table and pending bits (BAR 1)."),
        ("rd8", "isr", BAR4 + 0x1000),
        ("rd32", "msix.entry0.address", BAR1 + 0x0), ("rd32", "msix.entry0.address-high", BAR1 + 0x4),
        ("rd32", "msix.entry0.data", BAR1 + 0x8), ("rd32", "msix.entry0.control", BAR1 + 0xc),
        ("rd32", "msix.entry1.control", BAR1 + 0x1c), ("rd32", "msix.pending", BAR1 + 0x800),
        ("#", "The start of the handshake: reset, acknowledge, driver, the features"),
        ("#", "(VIRTIO_F_VERSION_1 alone), features OK."),
        ("wr8", common(0x14), 0), ("rd8", "device-status.reset", common(0x14)),
        ("wr8", common(0x14), 1), ("wr8", common(0x14), 3), ("rd8", "device-status.driver", common(0x14)),
        ("wr32", common(0x08), 0), ("wr32", common(0x0c), 0),
        ("wr32", common(0x08), 1), ("wr32", common(0x0c), 1),
        ("wr32", common(0x08), 1), ("rd32", "driver-features.1", common(0x0c)),
        ("wr8", common(0x14), 0x0b), ("rd8", "device-status.features-ok", common(0x14)),
        ("wr16", common(0x16), 0), ("wr16", common(0x18), 4), ("rd16", "queue0.size.4", common(0x18)),
        ("#", "The queue's three areas, by halves; a queue that is not there."),
        ("wr32", common(0x20), 0x00101000), ("wr32", common(0x24), 0),
        ("wr32", common(0x28), 0x00102000), ("wr32", common(0x2c), 0),
        ("wr32", common(0x30), 0x00103000), ("wr32", common(0x34), 0),
        ("rd32", "queue0.desc", common(0x20)), ("rd32", "queue0.desc-high", common(0x24)),
        ("rd32", "queue0.driver", common(0x28)), ("rd32", "queue0.device", common(0x30)),
        ("wr16", common(0x16), 5), ("rd16", "queue-select.5", common(0x16)),
        ("rd16", "queue5.size", common(0x18)), ("rd32", "queue5.desc", common(0x20)),
        ("wr16", common(0x16), 0),
        ("#", "MSI-X: an entry of the table, the message control register's writable"),
        ("#", "bits, vectors for the configuration and the queue (one that is not in"),
        ("#", "the table is refused)."),
        ("wr32", BAR1 + 0x0, 0xfee00000), ("wr32", BAR1 + 0x4, 0),
        ("wr32", BAR1 + 0x8, 0x41), ("wr32", BAR1 + 0xc, 0),
        ("rd32", "msix.entry0.address.written", BAR1 + 0x0), ("rd32", "msix.entry0.data.written", BAR1 + 0x8),
        ("rd32", "msix.entry0.control.written", BAR1 + 0xc),
        ("wr16", cfg(0x9a), 0xffff), ("rd16", "msix.control.ones", cfg(0x9a)),
        ("wr16", cfg(0x9a), 0x8000), ("rd16", "msix.control.enabled", cfg(0x9a)),
        ("wr16", common(0x10), 0), ("rd16", "msix-config.0", common(0x10)),
        ("wr16", common(0x10), 7), ("rd16", "msix-config.7", common(0x10)),
        ("wr16", common(0x1a), 0), ("rd16", "queue0.msix.0", common(0x1a)),
        ("wr16", common(0x1a), 7), ("rd16", "queue0.msix.7", common(0x1a)),
        ("wr16", common(0x1a), 1), ("rd16", "queue0.msix.1", common(0x1a)),
        ("wr16", common(0x1c), 1), ("rd16", "queue0.enable.1", common(0x1c)),
        ("rd32", "msix.pending.after", BAR1 + 0x800), ("rd8", "isr.after", BAR4 + 0x1000),
        ("#", "The same configuration space through the I/O ports."),
        ("outl", 0xcf8, 0x80000000 | (9 << 11)), ("inl", "ports.id", 0xcfc),
        ("outl", 0xcf8, 0x80000000 | (9 << 11) | 0x08), ("inl", "ports.class", 0xcfc),
        ("inb", "ports.class.byte3", 0xcff),
        ("outl", 0xcf8, 0x80000000 | (3 << 11)), ("inl", "ports.empty-slot", 0xcfc),
        ("outl", 0xcf8, 9 << 11), ("inl", "ports.not-enabled", 0xcfc),
        ("inl", "ports.address", 0xcf8),
        ("#", "A reset takes it all back."),
        ("wr8", common(0x14), 0), ("rd8", "device-status.reset-again", common(0x14)),
        ("wr16", common(0x16), 0), ("rd16", "queue0.size.after-reset", common(0x18)),
        ("rd16", "queue0.msix.after-reset", common(0x1a)),
        ("rd16", "queue0.enable.after-reset", common(0x1c)), ("rd32", "queue0.desc.after-reset", common(0x20)),
        ("rd16", "msix-config.after-reset", common(0x10)), ("rd16", "msix.control.after-reset", cfg(0x9a)),
        ("rd32", "msix.entry0.data.after-reset", BAR1 + 0x8),
    ]
    return steps

def virtio_pci_identity(queues, config_words, features=True):
    """What a driver learns of a virtio device on PCI (slot 9) before it sets
    it up: its IDs, its features (unless `features` is false), its queues and
    their sizes (one more than `queues` is asked for), and `config_words`
    words of its configuration."""
    def script():
        cfg = lambda off: ECAM + (9 << 15) + off
        common = lambda off: BAR4 + off
        steps = [
            ("#", "The function, its MSI-X capability, and addresses for its BARs."),
            ("rd32", "id", cfg(0x00)), ("rd32", "class", cfg(0x08)), ("rd32", "subsystem", cfg(0x2c)),
            ("rd32", "msix", cfg(0x98)),
            ("wr16", cfg(0x04), 0),
            ("wr32", cfg(0x14), BAR1), ("wr32", cfg(0x20), BAR4), ("wr32", cfg(0x24), 0),
            ("wr16", cfg(0x04), 0x0006),
            ("#", "A reset first, as a driver does: the firmware may have used the device."),
            ("wr8", common(0x14), 0),
        ]
        if features:
            steps += [
                ("#", "The features by word."),
                ("wr32", common(0x00), 0), ("rd32", "features.0", common(0x04)),
                ("wr32", common(0x00), 1), ("rd32", "features.1", common(0x04)),
            ]
        steps += [("#", "The queues."), ("rd16", "queues", common(0x12))]
        for q in range(queues + 1):
            steps += [("wr16", common(0x16), q), ("rd16", f"queue{q}.size", common(0x18)),
                      ("rd16", f"queue{q}.notify-off", common(0x1e))]
        steps += [("#", "The device's configuration.")]
        steps += [("rd32", f"config.{4 * i:02x}", BAR4 + 0x2000 + 4 * i) for i in range(config_words)]
        steps += [("rd8", "config-generation", common(0x15)), ("rd8", "device-status", common(0x14))]
        return steps
    return script

# QEMU's RISC-V `virt` machine: where its devices are.
RV_CLINT = 0x2000000
RV_PLIC = 0xc000000
RV_UART = 0x10000000
RV_VIRTIO_FIRST = 0x10001000
RV_VIRTIO_LAST = 0x10008000
RV_QEMU_ARGS = "-global virtio-mmio.force-legacy=false -device virtio-rng-device"
# The second of the machine's two flashes; the first is where the machine
# would start from if it had an image.
RV_FLASH = 0x22000000
RV_FLASH_SECTOR = 0x40000

def riscv(name):
    """Whether the guest `name` is for the RISC-V `virt` machine (no page
    tables in the KMiri test: the devices are at their physical addresses)."""
    return name.startswith("riscv-")

def riscv_plic():
    prio = lambda s: RV_PLIC + 4 * s
    pending, enable = RV_PLIC + 0x1000, RV_PLIC + 0x2000
    threshold, claim = RV_PLIC + 0x200000, RV_PLIC + 0x200004
    ier = RV_UART + 1
    bit = 1 << 10
    return [
        ("#", "As the machine starts."),
        ("rd32", "priority.10", prio(10)), ("rd32", "pending", pending), ("rd32", "enable", enable),
        ("rd32", "threshold", threshold), ("rd32", "claim.idle", claim),
        ("#", "A priority is 0 to 7; so is the threshold."),
        ("wr32", prio(10), 7), ("rd32", "priority.10.7", prio(10)),
        ("wr32", prio(10), 8), ("rd32", "priority.10.8", prio(10)),
        ("wr32", prio(10), 0xffffffff), ("rd32", "priority.10.ones", prio(10)),
        ("wr32", prio(10), 0),
        ("wr32", prio(0), 5), ("rd32", "priority.0", prio(0)),
        ("wr32", threshold, 7), ("rd32", "threshold.7", threshold),
        ("wr32", threshold, 8), ("rd32", "threshold.8", threshold),
        ("wr32", threshold, 0xffffffff), ("rd32", "threshold.ones", threshold),
        ("wr32", threshold, 0),
        ("wr32", enable, 0xffffffff), ("rd32", "enable.ones", enable),
        ("wr32", enable, 0),
        ("#", "The UART (source 10) holds its line high: \"transmit holding register"),
        ("#", "empty\" with that interrupt enabled. Nothing to claim while the source's"),
        ("#", "priority is 0, while it is not enabled, or while its priority is not"),
        ("#", "above the threshold."),
        ("wr8", ier, 2),
        ("rd32", "pending.raised", pending), ("rd32", "claim.not-enabled.priority-0", claim),
        ("wr32", enable, bit), ("rd32", "claim.priority-0", claim),
        ("wr32", prio(10), 1), ("wr32", enable, 0), ("rd32", "claim.not-enabled", claim),
        ("rd32", "pending.not-enabled", pending),
        ("wr32", enable, bit), ("wr32", threshold, 1), ("rd32", "claim.at-threshold", claim),
        ("wr32", threshold, 0),
        ("#", "Claimed, the source is not pending, though the line is still high."),
        ("rd32", "claim", claim), ("rd32", "pending.claimed", pending), ("rd32", "claim.again", claim),
        ("#", "Completed with the line still high."),
        ("wr32", claim, 10), ("rd32", "pending.completed.line-high", pending),
        ("rd32", "claim.after-complete", claim),
        ("#", "The line falls while the source is claimed."),
        ("wr8", ier, 0), ("rd32", "pending.claimed.line-low", pending),
        ("wr32", claim, 10), ("rd32", "pending.line-low", pending), ("rd32", "claim.line-low", claim),
        ("#", "The line rises and falls before anything claims the source."),
        ("wr8", ier, 2), ("wr8", ier, 0),
        ("rd32", "pending.raised-and-dropped", pending), ("rd32", "claim.raised-and-dropped", claim),
        ("#", "A completion of a source that is not claimed changes nothing."),
        ("wr8", ier, 2), ("wr32", claim, 10),
        ("rd32", "pending.completed-unclaimed", pending), ("rd32", "claim.completed-unclaimed", claim),
        ("#", "A completion while the source is not enabled."),
        ("wr32", enable, 0), ("wr32", claim, 10), ("wr32", enable, bit),
        ("rd32", "pending.completed-while-disabled", pending),
        ("rd32", "claim.completed-while-disabled", claim),
        ("wr32", claim, 10), ("rd32", "claim.completed-again", claim),
        ("wr8", ier, 0), ("wr32", claim, 10), ("wr32", enable, 0), ("wr32", prio(10), 0),
    ]

def riscv_clint():
    msip, cmp, mtime = RV_CLINT, RV_CLINT + 0x4000, RV_CLINT + 0xbff8
    return [
        ("#", "The software interrupt bit of hart 0: only bit 0 is there."),
        ("rd32", "msip", msip),
        ("wr32", msip, 1), ("rd32", "msip.1", msip),
        ("wr32", msip, 0), ("rd32", "msip.0", msip),
        ("wr32", msip, 0xffffffff), ("rd32", "msip.ones", msip),
        ("wr32", msip, 2), ("rd32", "msip.2", msip),
        ("wr32", msip, 0),
        ("#", "The timer compare register of hart 0, by halves: as the machine starts,"),
        ("#", "and written."),
        ("rd32", "mtimecmp.low", cmp), ("rd32", "mtimecmp.high", cmp + 4),
        ("wr32", cmp, 0x12345678), ("wr32", cmp + 4, 0x9abcdef0),
        ("rd32", "mtimecmp.low.written", cmp), ("rd32", "mtimecmp.high.written", cmp + 4),
        ("wr32", cmp, 0xffffffff), ("wr32", cmp + 4, 0xffffffff),
        ("#", "The high half of the time: 0 for the first minutes."),
        ("rd32", "mtime.high", mtime + 4),
    ]

def riscv_virtio_mmio():
    v, e = RV_VIRTIO_LAST, RV_VIRTIO_FIRST
    return [
        ("#", "A slot with no device behind it."),
        ("rd32", "empty.magic", e + 0x000), ("rd32", "empty.version", e + 0x004),
        ("rd32", "empty.device-id", e + 0x008), ("rd32", "empty.vendor", e + 0x00c),
        ("#", "The entropy device: who it is, its features by word, its queues."),
        ("rd32", "magic", v + 0x000), ("rd32", "version", v + 0x004),
        ("rd32", "device-id", v + 0x008), ("rd32", "vendor", v + 0x00c),
        ("wr32", v + 0x014, 0), ("rd32", "features.0", v + 0x010),
        ("wr32", v + 0x014, 1), ("rd32", "features.1", v + 0x010),
        ("wr32", v + 0x014, 2), ("rd32", "features.2", v + 0x010),
        ("wr32", v + 0x030, 0), ("rd32", "queue0.max", v + 0x034), ("rd32", "queue0.ready", v + 0x044),
        ("wr32", v + 0x030, 1), ("rd32", "queue1.max", v + 0x034),
        ("wr32", v + 0x030, 0),
        ("rd32", "interrupt-status", v + 0x060), ("rd32", "status", v + 0x070),
        ("rd32", "config-generation", v + 0x0fc),
        ("#", "The start of the handshake: reset, acknowledge, driver, the features"),
        ("#", "(VIRTIO_F_VERSION_1 alone), features OK, driver OK; then a reset."),
        ("wr32", v + 0x070, 0), ("rd32", "status.reset", v + 0x070),
        ("wr32", v + 0x070, 1), ("wr32", v + 0x070, 3), ("rd32", "status.driver", v + 0x070),
        ("wr32", v + 0x024, 0), ("wr32", v + 0x020, 0),
        ("wr32", v + 0x024, 1), ("wr32", v + 0x020, 1),
        ("wr32", v + 0x070, 0x0b), ("rd32", "status.features-ok", v + 0x070),
        ("wr32", v + 0x070, 0x0f), ("rd32", "status.driver-ok", v + 0x070),
        ("rd32", "interrupt-status.driver-ok", v + 0x060),
        ("wr32", v + 0x070, 0), ("rd32", "status.reset-again", v + 0x070),
        ("rd32", "queue0.ready.after-reset", v + 0x044),
    ]

def riscv_virtio_gpu():
    v = RV_VIRTIO_LAST
    steps = [
        ("#", "Who it is; a reset; its features by word."),
        ("rd32", "magic", v + 0x000), ("rd32", "version", v + 0x004),
        ("rd32", "device-id", v + 0x008), ("rd32", "vendor", v + 0x00c),
        ("wr32", v + 0x070, 0),
        ("wr32", v + 0x014, 0), ("rd32", "features.0", v + 0x010),
        ("wr32", v + 0x014, 1), ("rd32", "features.1", v + 0x010),
        ("#", "Its queues (control and cursor) and its configuration."),
    ]
    for q in range(3):
        steps += [("wr32", v + 0x030, q), ("rd32", f"queue{q}.max", v + 0x034)]
    steps += [("wr32", v + 0x030, 0)]
    steps += [("rd32", name, v + 0x100 + 4 * i)
              for i, name in enumerate(["events-read", "events-clear", "scanouts", "capsets"])]
    steps += [("rd32", "config-generation", v + 0x0fc), ("rd32", "status", v + 0x070)]
    return steps

# The virtio keyboard's configuration space (QEMU's `cfg_size`): the 8-byte
# header and the largest entry, the key bits (29 bytes).
KEYBOARD_CFG_SIZE = 37

def virtio_keyboard_config(cfg, prefix=""):
    """What a driver finds in a virtio keyboard's configuration space at
    `cfg(offset)`: every selection it may make, by bytes as Linux and Asterinas
    write them, and each whole space by words; the device's copy of the space
    (a read fills it, a write selects what it holds); accesses past the space."""
    def select(name, sel, sub, words=True):
        steps = [("wr8", cfg(0), sel), ("wr8", cfg(1), sub), ("rd8", f"{prefix}{name}.size", cfg(2))]
        if words:
            steps += [("rd32", f"{prefix}{name}.{4 * i:02x}", cfg(4 * i)) for i in range(KEYBOARD_CFG_SIZE // 4)]
            steps += [("rd8", f"{prefix}{name}.{KEYBOARD_CFG_SIZE - 1:02x}", cfg(KEYBOARD_CFG_SIZE - 1))]
        else:
            steps += [("rd32", f"{prefix}{name}.00", cfg(0)), ("rd32", f"{prefix}{name}.08", cfg(8))]
        return steps
    steps = [("#", "The entries the keyboard has.")]
    steps += select("name", 0x01, 0)
    steps += select("devids", 0x03, 0)
    steps += select("ev-key", 0x11, 0x01)
    steps += select("ev-led", 0x11, 0x11)
    steps += select("ev-rep", 0x11, 0x14)
    steps += [("#", "Selections that name nothing.")]
    for name, sel, sub in [("unset", 0, 0), ("serial", 0x02, 0), ("props", 0x10, 0), ("ev-syn", 0x11, 0),
                           ("ev-rel", 0x11, 0x02), ("ev-abs", 0x11, 0x03), ("ev-msc", 0x11, 0x04),
                           ("abs-info", 0x12, 0), ("name.subsel-1", 0x01, 1)]:
        steps += select(name, sel, sub, words=False)
    steps += [
        ("#", "A read fills the device's copy of the space, whose first two bytes a"),
        ("#", "write of `select` alone keeps: after a read of nothing, subsel 0..."),
        ("wr8", cfg(0), 0x11), ("wr8", cfg(1), 0x05), ("rd8", f"{prefix}copy.nothing.size", cfg(2)),
        ("wr8", cfg(0), 0x01), ("rd8", f"{prefix}copy.select-alone.size", cfg(2)),
        ("rd32", f"{prefix}copy.select-alone.00", cfg(0)),
        ("#", "... and without the read, the subsel written."),
        ("wr8", cfg(0), 0x11), ("wr8", cfg(1), 0x05),
        ("wr8", cfg(0), 0x01), ("rd8", f"{prefix}copy.no-read.size", cfg(2)),
        ("#", "Wider writes; a write to `size`."),
        ("wr32", cfg(0), 0x0111), ("rd8", f"{prefix}write32.size", cfg(2)),
        ("wr16", cfg(0), 0x0001), ("rd8", f"{prefix}write16.size", cfg(2)),
        ("wr8", cfg(2), 0x40), ("rd8", f"{prefix}write-size.size", cfg(2)),
        ("#", "Past the space: reads see all ones, a write does nothing."),
        ("wr8", cfg(0), 0x11), ("wr8", cfg(1), 0x01),
        ("rd8", f"{prefix}past.24", cfg(KEYBOARD_CFG_SIZE - 1)),
        ("rd8", f"{prefix}past.25", cfg(KEYBOARD_CFG_SIZE)),
        ("rd16", f"{prefix}past.24.16", cfg(KEYBOARD_CFG_SIZE - 1)),
        ("rd32", f"{prefix}past.24.32", cfg(KEYBOARD_CFG_SIZE - 1)),
        ("rd32", f"{prefix}past.40", cfg(0x40)),
        ("wr8", cfg(0x28), 0x01), ("rd8", f"{prefix}past.written.size", cfg(2)),
    ]
    return steps

def riscv_virtio_keyboard():
    v = RV_VIRTIO_LAST
    cfg = lambda off: v + 0x100 + off
    steps = [
        ("#", "Who it is; a reset; its features by word; its queues."),
        ("rd32", "magic", v + 0x000), ("rd32", "version", v + 0x004),
        ("rd32", "device-id", v + 0x008), ("rd32", "vendor", v + 0x00c),
        ("wr32", v + 0x070, 0),
        ("wr32", v + 0x014, 0), ("rd32", "features.0", v + 0x010),
        ("wr32", v + 0x014, 1), ("rd32", "features.1", v + 0x010),
    ]
    for q in range(3):
        steps += [("wr32", v + 0x030, q), ("rd32", f"queue{q}.max", v + 0x034)]
    steps += [
        ("wr32", v + 0x030, 0),
        ("#", "Acknowledge and driver: the transport of KMiri's model (rust-vmm's) takes"),
        ("#", "writes to the space only then, and drivers write it only then."),
        ("wr32", v + 0x070, 1), ("wr32", v + 0x070, 3),
    ]
    steps += virtio_keyboard_config(cfg)
    steps += [
        ("#", "Before DRIVER_OK a write notifies nothing; after, each write sets both"),
        ("#", "bits of the interrupt status and moves the generation on."),
        ("rd32", "interrupt-status", v + 0x060), ("rd32", "config-generation", v + 0x0fc),
        ("wr32", v + 0x024, 0), ("wr32", v + 0x020, 0),
        ("wr32", v + 0x024, 1), ("wr32", v + 0x020, 1),
        ("wr32", v + 0x070, 0x0b), ("wr32", v + 0x070, 0x0f), ("rd32", "status.driver-ok", v + 0x070),
        ("rd32", "interrupt-status.driver-ok", v + 0x060),
        ("wr8", cfg(0), 0x03), ("rd32", "interrupt-status.written", v + 0x060),
        ("rd32", "config-generation.written", v + 0x0fc),
        ("wr8", cfg(1), 0x00), ("rd32", "config-generation.written-twice", v + 0x0fc),
        ("rd8", "size.driver-ok", cfg(2)), ("rd32", "interrupt-status.read", v + 0x060),
        ("wr32", v + 0x064, 3), ("rd32", "interrupt-status.acknowledged", v + 0x060),
        ("wr8", cfg(0x28), 0x01), ("rd32", "interrupt-status.past", v + 0x060),
        ("#", "A reset keeps the generation and the selection."),
        ("wr32", v + 0x070, 0), ("rd32", "config-generation.reset", v + 0x0fc),
        ("rd8", "size.reset", cfg(2)),
        ("wr32", v + 0x070, 1), ("wr32", v + 0x070, 3),
        ("wr8", cfg(0), 0x01), ("rd32", "interrupt-status.reset", v + 0x060),
        ("rd32", "config-generation.reset.written", v + 0x0fc),
        ("rd32", "status", v + 0x070),
    ]
    return steps

def pci_virtio_keyboard():
    cfg = lambda off: BAR4 + 0x2000 + off
    common = lambda off: BAR4 + off
    steps = virtio_pci_identity(2, 1)()
    steps += virtio_keyboard_config(cfg)
    steps += [
        ("#", "After DRIVER_OK a write sets both bits of the interrupt status and raises"),
        ("#", "the configuration vector: pending, its entry being masked."),
        ("wr32", BAR1 + 0x0, 0xfee00000), ("wr32", BAR1 + 0x4, 0), ("wr32", BAR1 + 0x8, 0x41),
        ("wr16", ECAM + (9 << 15) + 0x9a, 0x8000),
        ("wr16", common(0x10), 0), ("rd16", "msix-config", common(0x10)),
        ("wr8", common(0x14), 1), ("wr8", common(0x14), 3),
        ("wr32", common(0x08), 1), ("wr32", common(0x0c), 1),
        ("wr8", common(0x14), 0x0b), ("wr8", common(0x14), 0x0f),
        ("rd8", "device-status.driver-ok", common(0x14)),
        ("rd8", "config-generation.driver-ok", common(0x15)), ("rd32", "msix.pending.driver-ok", BAR1 + 0x800),
        ("wr8", cfg(0), 0x01), ("rd8", "config-generation.written", common(0x15)),
        ("rd32", "msix.pending.written", BAR1 + 0x800), ("rd8", "isr.written", BAR4 + 0x1000),
        ("rd8", "isr.read", BAR4 + 0x1000),
        ("#", "Without a configuration vector: the interrupt status alone."),
        ("wr16", common(0x10), 0xffff),
        ("wr8", cfg(1), 0x00), ("rd8", "isr.no-vector", BAR4 + 0x1000),
        ("rd8", "config-generation.no-vector", common(0x15)),
        ("#", "A reset keeps the generation."),
        ("wr8", common(0x14), 0), ("rd8", "config-generation.reset", common(0x15)),
        ("rd8", "size.reset", cfg(2)),
    ]
    return steps

def riscv_pflash():
    f = RV_FLASH
    return [
        ("#", "The array is memory to the kernel, which looks at it before anything else."),
        ("touch", f),
        ("#", "Erase the first sector: whatever it held, it is all ones afterwards."),
        ("#", "After a command a load reads the status, until a read-array command."),
        ("wr32", f, 0x20), ("wr32", f, 0xd0), ("rd32", "erase.status", f),
        ("wr32", f, 0xff),
        ("rd32", "erased.first", f), ("rd32", "erased.last", f + RV_FLASH_SECTOR - 4),
        ("#", "Program a word: the command, then the data, at the word's address."),
        ("wr32", f + 8, 0x40), ("wr32", f + 8, 0x12345678),
        ("rd32", "program.status", f + 8), ("rd32", "program.status.elsewhere", f + 0x100),
        ("wr32", f, 0xff),
        ("rd32", "programmed", f + 8), ("rd32", "programmed.next", f + 0xc),
        ("#", "Programming it again replaces what was there."),
        ("wr32", f + 8, 0x10), ("wr32", f + 8, 0xffff0000), ("wr32", f, 0xff),
        ("rd32", "programmed-again", f + 8),
        ("#", "Narrower accesses."),
        ("wr16", f + 0x10, 0x40), ("wr16", f + 0x10, 0xbeef), ("rd16", "program16.status", f + 0x10),
        ("wr16", f, 0xff),
        ("rd16", "programmed16", f + 0x10), ("rd32", "programmed16.word", f + 0x10),
        ("rd8", "programmed16.byte1", f + 0x11),
        ("wr8", f + 0x20, 0x40), ("wr8", f + 0x20, 0x5a), ("rd8", "program8.status", f + 0x20),
        ("wr8", f, 0xff),
        ("rd8", "programmed8", f + 0x20), ("rd32", "programmed8.word", f + 0x20),
        ("#", "The status register by its command; clearing it goes back to the array."),
        ("wr32", f, 0x70), ("rd32", "status", f + 8), ("rd16", "status16", f + 8), ("rd8", "status8", f + 8),
        ("wr32", f, 0x50), ("rd32", "status-cleared", f + 8),
        ("#", "A code that is no command, and the AMD probe, select the array."),
        ("wr32", f, 0x70), ("wr32", f, 0x33), ("rd32", "no-command", f + 8),
        ("wr32", f, 0x70), ("wr32", f, 0xf0), ("rd32", "amd-probe", f + 8),
        ("#", "An erase is done by its first store; read-array instead of the"),
        ("#", "confirmation ends it too."),
        ("wr32", f + 8, 0x20), ("wr32", f, 0xff),
        ("rd32", "erased-without-confirm", f + 8), ("rd32", "erased-without-confirm.16", f + 0x10),
    ]

def unassigned():
    steps = []
    for name, addr in (("above-ram", 0x1000_0000), ("below-pci-hole", 0x8000_0000),
                       ("pci-hole", 0xc000_0000), ("chipset", 0xfed2_0000)):
        steps += [
            ("rd32", name, addr), ("rd16", f"{name}.16", addr), ("rd8", f"{name}.8", addr),
            ("wr32", addr, 0x12345678), ("rd32", f"{name}.after-wr32", addr),
            ("wr8", addr + 1, 0x9a), ("rd32", f"{name}.after-wr8", addr),
        ]
    return steps + [
        ("#", "A port that nothing decodes."),
        ("inb", "port", 0x1234), ("inl", "port.32", 0x1234),
        ("outb", 0x1234, 0x12), ("inb", "port.after-outb", 0x1234),
    ]

DEVICES = {
    "uart16550": (
        "The 16550 UART at COM1 (ports 0x3f8 to 0x3ff): its registers as a driver finds\n"
        "them, the divisor latch, the \"transmit holding register empty\" interrupt, FIFO\n"
        "control and loopback. Nothing is connected to the port, so nothing is received.",
        "uart16550-port.toml", uart16550),
    "i8042": (
        "The i8042 keyboard controller (ports 0x60 and 0x64) with its keyboard and its\n"
        "mouse: every answer to the controller, keyboard and mouse commands, with the\n"
        "status register before each byte.",
        "i8042.toml", i8042),
    "ioapic": (
        "The I/O APIC at 0xfec00000: its ID, version and arbitration registers, the\n"
        "redirection table entries as they start and what they keep of a write, and\n"
        "the register numbers and offsets that are not registers.",
        "hpet.toml", ioapic),
    "lapic": (
        "The boot CPU's local APIC at 0xfee00000: its registers as the firmware leaves\n"
        "them and what they keep of a write. The timer stays stopped and no interrupt\n"
        "is sent.",
        "lapic.toml", lapic),
    "hpet": (
        "The HPET at 0xfed00000 while it is disabled: capabilities, configuration,\n"
        "counter and the timers' registers as the firmware leaves them, and what they\n"
        "keep of a write.",
        "hpet.toml", hpet),
    "pci-virtio-rng": (
        "A virtio entropy device on PCI (the modern transport) in slot 9 of bus 0, and\n"
        "the host bridge: the configuration space through the memory-mapped window,\n"
        "the BARs, the capabilities, the common configuration, MSI-X, and the start of\n"
        "the virtio handshake. The guest gives the BARs their addresses itself.",
        "qemu-ref-pci.toml", pci_virtio_rng,
        "-device virtio-rng-pci,addr=09,disable-legacy=on"),
    "pci-virtio-net": (
        "A virtio network device on PCI, as a driver finds it: its IDs, features,\n"
        "queues and configuration (the MAC address, the status). QEMU's has a `user`\n"
        "network behind it, which has no virtio-net header of its own.",
        "qemu-ref-pci-net.toml", virtio_pci_identity(3, 6),
        "-netdev user,id=n0,restrict=on -device virtio-net-pci,addr=09,disable-legacy=on,netdev=n0"),
    "pci-virtio-console": (
        "A virtio console device on PCI, as a driver finds it: its IDs, features,\n"
        "queues and configuration.",
        "qemu-ref-pci-console.toml", virtio_pci_identity(4, 3),
        "-device virtio-serial-pci,addr=09,disable-legacy=on"),
    "pci-virtio-blk": (
        "A virtio block device on PCI, as a driver finds it: its IDs, its queue and\n"
        "the capacity (a disk of 8 sectors). Not its features: QEMU's offers many that\n"
        "the model does not (see the README).",
        "qemu-ref-pci-blk.toml", virtio_pci_identity(1, 3, features=False),
        "-drive if=none,id=d0,driver=null-co,size=4096,read-zeroes=on "
        "-device virtio-blk-pci,addr=09,disable-legacy=on,drive=d0"),
    "riscv-plic": (
        "The PLIC of QEMU's RISC-V `virt` machine, context 0 (machine mode of hart 0):\n"
        "priorities, the threshold, the enable bits, and what is pending and what a\n"
        "claim returns while the UART (source 10) raises and lowers its line, around\n"
        "claims and completions.",
        "qemu-ref-riscv.toml", riscv_plic, RV_QEMU_ARGS),
    "riscv-clint": (
        "The CLINT of QEMU's RISC-V `virt` machine: the software interrupt bit and the\n"
        "timer compare register of hart 0.",
        "qemu-ref-riscv.toml", riscv_clint, RV_QEMU_ARGS),
    "riscv-virtio-mmio": (
        "The virtio MMIO transport (version 2) on QEMU's RISC-V `virt` machine: a slot\n"
        "with no device, and an entropy device in the last slot, up to the start of\n"
        "the virtio handshake.",
        "qemu-ref-riscv.toml", riscv_virtio_mmio, RV_QEMU_ARGS),
    "riscv-virtio-gpu": (
        "A virtio GPU on the MMIO transport of QEMU's RISC-V `virt` machine, as a\n"
        "driver finds it: its features, queues and configuration.",
        "qemu-ref-riscv-gpu.toml", riscv_virtio_gpu,
        "-global virtio-mmio.force-legacy=false -device virtio-gpu-device"),
    "pci-virtio-keyboard": (
        "A virtio keyboard on PCI: its IDs, features and queues, every selection of\n"
        "its configuration space, the device's copy of the space, and the\n"
        "configuration change a write makes once the driver has set DRIVER_OK.",
        "qemu-ref-pci-keyboard.toml", pci_virtio_keyboard,
        "-device virtio-keyboard-pci,addr=09,disable-legacy=on"),
    "riscv-virtio-keyboard": (
        "A virtio keyboard on the MMIO transport of QEMU's RISC-V `virt` machine: its\n"
        "features and queues, every selection of its configuration space, the\n"
        "device's copy of the space, and the configuration change a write makes once\n"
        "the driver has set DRIVER_OK.",
        "qemu-ref-riscv-keyboard.toml", riscv_virtio_keyboard,
        "-global virtio-mmio.force-legacy=false -device virtio-keyboard-device"),
    "riscv-pflash": (
        "The CFI flash of QEMU's RISC-V `virt` machine (the second of its two, without\n"
        "an image): erase, program with accesses of 4, 2 and 1 bytes, the status\n"
        "register, and the ways back to the array.",
        "qemu-ref-riscv-pflash.toml", riscv_pflash, RV_QEMU_ARGS),
    "unassigned": (
        "Physical addresses of the PC that are neither RAM (the guest has 64 MiB, the\n"
        "test 128 MiB) nor a device's: what a load reads there and what is left of a\n"
        "store. And a port that nothing decodes.",
        "physical-copy.toml", unassigned),
}

def c_guest(name, doc, steps):
    out = ["/* Generated by dev/qemu-reference/gen.py; edit the script there.\n *"]
    out += [f" * {l}".rstrip() for l in doc.split("\n")]
    out += [" */", f'#include "{"guest-riscv.h" if riscv(name) else "guest.h"}"', ""]
    if any(s[0] == "drain" for s in steps):
        out += ["static void drain(const char *status, const char *name, const char *end, int max) {",
                "    for (int i = 0; i < max; i++) {",
                "        unsigned s = inb(0x64);",
                "        if (!(s & 1))",
                "            break;",
                "        line(status, s);",
                "        line(name, inb(0x60));",
                "    }",
                "    line(end, inb(0x64));",
                "}", ""]
    out += ["void main(void) {"]
    for s in steps:
        if s[0] == "#":
            out.append(f"    /* {s[1]} */")
        elif s[0] == "outb":
            out.append(f"    outb({s[1]:#x}, {s[2]:#x});")
        elif s[0] == "inb":
            out.append(f'    line("{s[1]}", inb({s[2]:#x}));')
        elif s[0] == "outl":
            out.append(f"    outl({s[1]:#x}, {s[2]:#x}u);")
        elif s[0] == "inl":
            out.append(f'    line("{s[1]}", inl({s[2]:#x}));')
        elif s[0] in ("wr32", "wr16", "wr8"):
            out.append(f"    {s[0]}({s[1]:#x}u, {s[2]:#x}u);")
        elif s[0] in ("rd32", "rd16", "rd8"):
            out.append(f'    line("{s[1]}", {s[0]}({s[2]:#x}u));')
        elif s[0] == "touch":
            out.append(f"    touch({s[1]:#x}u);")
        elif s[0] == "ioapic_w":
            out.append(f"    ioapic_write({s[1]:#x}, {s[2]:#x}u);")
        elif s[0] == "ioapic_r":
            out.append(f'    line("{s[1]}", ioapic_read({s[2]:#x}));')
        elif s[0] == "drain":
            out.append(f'    drain("{s[1]}.status", "{s[1]}", "{s[1]}.end", {s[2]});')
    out += ["    finish();", "}", ""]
    return "\n".join(out)

def rust_test(name, doc, toml, steps):
    mmio = any(s[0] in ("wr32", "rd32", "wr16", "rd16", "wr8", "rd8", "ioapic_w", "ioapic_r") for s in steps)
    out = [f"//@compile-flags: -Zkmiri-toml=dev/test_utils/{toml} -Zmiri-permissive-provenance",
           "// Generated by dev/qemu-reference/gen.py; edit the script there.", ""]
    out += [f"//! {l}".rstrip() for l in doc.split("\n")]
    out += ["//!",
            f"//! The same accesses as `dev/qemu-reference/{name}/{name}_guest.c` makes on QEMU;",
            "//! the expected output is what that guest printed there.", "",
            '#[path = "../../../dev/test_utils/qemu_ref.rs"]', "mod qemu_ref;", "",
            "use qemu_ref::*;", "", "fn main() {"]
    if mmio and not riscv(name):
        out.append("    map_devices();")
    for s in steps:
        if s[0] == "#":
            out.append(f"    // {s[1]}")
        elif s[0] == "outb":
            out.append(f"    outb({s[1]:#x}, {s[2]:#x});")
        elif s[0] == "inb":
            out.append(f'    line("{s[1]}", inb({s[2]:#x}).into());')
        elif s[0] == "outl":
            out.append(f"    outl({s[1]:#x}, {s[2]:#x});")
        elif s[0] == "inl":
            out.append(f'    line("{s[1]}", inl({s[2]:#x}));')
        elif s[0] in ("wr32", "wr16", "wr8"):
            out.append(f"    {s[0]}({s[1]:#x}, {s[2]:#x});")
        elif s[0] == "rd32":
            out.append(f'    line("{s[1]}", rd32({s[2]:#x}));')
        elif s[0] in ("rd16", "rd8"):
            out.append(f'    line("{s[1]}", {s[0]}({s[2]:#x}).into());')
        elif s[0] == "touch":
            out.append(f"    touch({s[1]:#x});")
        elif s[0] == "ioapic_w":
            out.append(f"    ioapic_write({s[1]:#x}, {s[2]:#x});")
        elif s[0] == "ioapic_r":
            out.append(f'    line("{s[1]}", ioapic_read({s[2]:#x}));')
        elif s[0] == "drain":
            out.append(f'    drain("{s[1]}", {s[2]});')
    out += ['    eprintln!("done");', "}", ""]
    return "\n".join(out)

def main():
    kmiri = sys.argv[1]
    for name, (doc, toml, script, *qemu_args) in DEVICES.items():
        steps = script()
        os.makedirs(f"{kmiri}/dev/qemu-reference/{name}", exist_ok=True)
        if qemu_args:
            open(f"{kmiri}/dev/qemu-reference/{name}/qemu-args", "w").write(qemu_args[0] + "\n")
        if riscv(name):
            open(f"{kmiri}/dev/qemu-reference/{name}/machine", "w").write("riscv64-virt\n")
        open(f"{kmiri}/dev/qemu-reference/{name}/{name}_guest.c", "w").write(c_guest(name, doc, steps))
        open(f"{kmiri}/tests/pass/kmiri/qemu-ref-{name}.rs", "w").write(rust_test(name, doc, toml, steps))
        print(name, len([s for s in steps if s[0] in ("inb", "inl", "rd32", "rd16", "rd8", "ioapic_r", "drain")]), "observations")

main()
