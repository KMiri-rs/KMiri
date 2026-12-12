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
#   ("wr32", addr, value)
#   ("rd32", name, addr)             prints name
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
}

def c_guest(name, doc, steps):
    out = ["/* Generated by dev/qemu-reference/gen.py; edit the script there.\n *"]
    out += [f" * {l}".rstrip() for l in doc.split("\n")]
    out += [" */", '#include "guest.h"', ""]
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
        elif s[0] == "wr32":
            out.append(f"    wr32({s[1]:#x}u, {s[2]:#x}u);")
        elif s[0] == "rd32":
            out.append(f'    line("{s[1]}", rd32({s[2]:#x}u));')
        elif s[0] == "ioapic_w":
            out.append(f"    ioapic_write({s[1]:#x}, {s[2]:#x}u);")
        elif s[0] == "ioapic_r":
            out.append(f'    line("{s[1]}", ioapic_read({s[2]:#x}));')
        elif s[0] == "drain":
            out.append(f'    drain("{s[1]}.status", "{s[1]}", "{s[1]}.end", {s[2]});')
    out += ["    finish();", "}", ""]
    return "\n".join(out)

def rust_test(name, doc, toml, steps):
    mmio = any(s[0] in ("wr32", "rd32", "ioapic_w", "ioapic_r") for s in steps)
    out = [f"//@compile-flags: -Zkmiri-toml=dev/test_utils/{toml} -Zmiri-permissive-provenance",
           "// Generated by dev/qemu-reference/gen.py; edit the script there.", ""]
    out += [f"//! {l}".rstrip() for l in doc.split("\n")]
    out += ["//!",
            f"//! The same accesses as `dev/qemu-reference/{name}/{name}_guest.c` makes on QEMU;",
            "//! the expected output is what that guest printed there.", "",
            '#[path = "../../../dev/test_utils/qemu_ref.rs"]', "mod qemu_ref;", "",
            "use qemu_ref::*;", "", "fn main() {"]
    if mmio:
        out.append("    map_devices();")
    for s in steps:
        if s[0] == "#":
            out.append(f"    // {s[1]}")
        elif s[0] == "outb":
            out.append(f"    outb({s[1]:#x}, {s[2]:#x});")
        elif s[0] == "inb":
            out.append(f'    line("{s[1]}", inb({s[2]:#x}).into());')
        elif s[0] == "wr32":
            out.append(f"    wr32({s[1]:#x}, {s[2]:#x});")
        elif s[0] == "rd32":
            out.append(f'    line("{s[1]}", rd32({s[2]:#x}));')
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
    for name, (doc, toml, script) in DEVICES.items():
        steps = script()
        os.makedirs(f"{kmiri}/dev/qemu-reference/{name}", exist_ok=True)
        open(f"{kmiri}/dev/qemu-reference/{name}/{name}_guest.c", "w").write(c_guest(name, doc, steps))
        open(f"{kmiri}/tests/pass/kmiri/qemu-ref-{name}.rs", "w").write(rust_test(name, doc, toml, steps))
        print(name, len([s for s in steps if s[0] in ("inb", "rd32", "ioapic_r", "drain")]), "observations")

main()
