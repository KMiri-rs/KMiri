#!/usr/bin/env python3
"""Writes, for each device script below, the bare-metal guest that makes the
script's accesses on QEMU and the KMiri test that makes the same ones.

    dev/qemu-reference/gen.py KMIRI_DIR

A script is a list of steps: a write to a device's registers, or a read that is
printed as `name=<hex>`. The guest (`dev/qemu-reference/NAME/NAME_guest.c`,
run by `common/run.sh NAME`) prints on QEMU's UART; the test
(`tests/pass/kmiri/qemu-ref-NAME.rs`) prints on standard error, and its
expected output (`.stderr`) is what the guest printed on QEMU. Both come from
the same steps, so they cannot differ in what they access.
"""
import os, sys

# Steps:
#   ("#", text)                      a comment
#   ("wr32", addr, value)            also wr16 and wr8
#   ("rd32", name, addr)             prints name; also rd16 and rd8

# QEMU's RISC-V `virt` machine: where its virtio devices are.
RV_VIRTIO_FIRST = 0x10001000
RV_VIRTIO_LAST = 0x10008000
RV_QEMU_ARGS = "-global virtio-mmio.force-legacy=false -device virtio-rng-device"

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

def virtio_keyboard_config(cfg):
    """What a driver finds in a virtio keyboard's configuration space at
    `cfg(offset)`: every selection it may make, by bytes as Linux and Asterinas
    write them, and each whole space by words; the device's copy of the space
    (a read fills it, a write selects what it holds); accesses past the space."""
    def select(name, sel, sub, words=True):
        steps = [("wr8", cfg(0), sel), ("wr8", cfg(1), sub), ("rd8", f"{name}.size", cfg(2))]
        if words:
            steps += [("rd32", f"{name}.{4 * i:02x}", cfg(4 * i)) for i in range(KEYBOARD_CFG_SIZE // 4)]
            steps += [("rd8", f"{name}.{KEYBOARD_CFG_SIZE - 1:02x}", cfg(KEYBOARD_CFG_SIZE - 1))]
        else:
            steps += [("rd32", f"{name}.00", cfg(0)), ("rd32", f"{name}.08", cfg(8))]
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
        ("wr8", cfg(0), 0x11), ("wr8", cfg(1), 0x05), ("rd8", "copy.nothing.size", cfg(2)),
        ("wr8", cfg(0), 0x01), ("rd8", "copy.select-alone.size", cfg(2)),
        ("rd32", "copy.select-alone.00", cfg(0)),
        ("#", "... and without the read, the subsel written."),
        ("wr8", cfg(0), 0x11), ("wr8", cfg(1), 0x05),
        ("wr8", cfg(0), 0x01), ("rd8", "copy.no-read.size", cfg(2)),
        ("#", "Wider writes; a write to `size`."),
        ("wr32", cfg(0), 0x0111), ("rd8", "write32.size", cfg(2)),
        ("wr16", cfg(0), 0x0001), ("rd8", "write16.size", cfg(2)),
        ("wr8", cfg(2), 0x40), ("rd8", "write-size.size", cfg(2)),
        ("#", "Past the space: reads see all ones, a write does nothing."),
        ("wr8", cfg(0), 0x11), ("wr8", cfg(1), 0x01),
        ("rd8", "past.24", cfg(KEYBOARD_CFG_SIZE - 1)),
        ("rd8", "past.25", cfg(KEYBOARD_CFG_SIZE)),
        ("rd16", "past.24.16", cfg(KEYBOARD_CFG_SIZE - 1)),
        ("rd32", "past.24.32", cfg(KEYBOARD_CFG_SIZE - 1)),
        ("rd32", "past.40", cfg(0x40)),
        ("wr8", cfg(0x28), 0x01), ("rd8", "past.written.size", cfg(2)),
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

DEVICES = {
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
    "riscv-virtio-keyboard": (
        "A virtio keyboard on the MMIO transport of QEMU's RISC-V `virt` machine: its\n"
        "features and queues, every selection of its configuration space, the\n"
        "device's copy of the space, and the configuration change a write makes once\n"
        "the driver has set DRIVER_OK.",
        "qemu-ref-riscv-keyboard.toml", riscv_virtio_keyboard,
        "-global virtio-mmio.force-legacy=false -device virtio-keyboard-device"),
}

def c_guest(name, doc, steps):
    out = ["/* Generated by dev/qemu-reference/gen.py; edit the script there.\n *"]
    out += [f" * {l}".rstrip() for l in doc.split("\n")]
    out += [" */", '#include "guest.h"', ""]
    out += ["void main(void) {"]
    for s in steps:
        if s[0] == "#":
            out.append(f"    /* {s[1]} */")
        elif s[0] in ("wr32", "wr16", "wr8"):
            out.append(f"    {s[0]}({s[1]:#x}u, {s[2]:#x}u);")
        elif s[0] in ("rd32", "rd16", "rd8"):
            out.append(f'    line("{s[1]}", {s[0]}({s[2]:#x}u));')
    out += ["    finish();", "}", ""]
    return "\n".join(out)

def rust_test(name, doc, toml, steps):
    out = [f"//@compile-flags: -Zkmiri-toml=dev/test_utils/{toml} -Zmiri-permissive-provenance",
           "// Generated by dev/qemu-reference/gen.py; edit the script there.", ""]
    out += [f"//! {l}".rstrip() for l in doc.split("\n")]
    out += ["//!",
            f"//! The same accesses as `dev/qemu-reference/{name}/{name}_guest.c` makes on QEMU;",
            "//! the expected output is what that guest printed there.", "",
            '#[path = "../../../dev/test_utils/qemu_ref.rs"]', "mod qemu_ref;", "",
            "use qemu_ref::*;", "", "fn main() {"]
    for s in steps:
        if s[0] == "#":
            out.append(f"    // {s[1]}")
        elif s[0] in ("wr32", "wr16", "wr8"):
            out.append(f"    {s[0]}({s[1]:#x}, {s[2]:#x});")
        elif s[0] == "rd32":
            out.append(f'    line("{s[1]}", rd32({s[2]:#x}));')
        elif s[0] in ("rd16", "rd8"):
            out.append(f'    line("{s[1]}", {s[0]}({s[2]:#x}).into());')
    out += ['    eprintln!("done");', "}", ""]
    return "\n".join(out)

def main():
    kmiri = sys.argv[1]
    for name, (doc, toml, script, qemu_args) in DEVICES.items():
        steps = script()
        os.makedirs(f"{kmiri}/dev/qemu-reference/{name}", exist_ok=True)
        open(f"{kmiri}/dev/qemu-reference/{name}/qemu-args", "w").write(qemu_args + "\n")
        open(f"{kmiri}/dev/qemu-reference/{name}/{name}_guest.c", "w").write(c_guest(name, doc, steps))
        open(f"{kmiri}/tests/pass/kmiri/qemu-ref-{name}.rs", "w").write(rust_test(name, doc, toml, steps))
        print(name, len([s for s in steps if s[0] in ("rd32", "rd16", "rd8")]), "observations")

main()
