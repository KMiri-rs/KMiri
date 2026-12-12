# Checking KMiri's device models against QEMU

KMiri's device models (`src/mirch`) follow QEMU's: the kernels KMiri runs are
developed and tested on QEMU, so QEMU is the machine they expect. A model
written after reading QEMU's source can still differ from what QEMU does.
This directory holds the programs that find such differences by running the
same accesses on QEMU itself.

## How it works

A reference guest is a small bare-metal program in C: a 32-bit multiboot
kernel for the PC (`q35`), or a machine-mode program for the RISC-V `virt`
machine (the guests whose names start with `riscv-`). It makes a fixed
sequence of accesses to one device and prints what it observes, one line per
observation (`name=<hex>`), on QEMU's debug console (PC) or UART (RISC-V).

For each guest there is a KMiri test, `tests/pass/kmiri/qemu-ref-NAME.rs`,
that makes the same accesses and prints the same lines on standard error. The
expected output of the test (`qemu-ref-NAME.stderr`) is the file the guest
wrote on QEMU (`NAME/result-qemu-<version>.txt`), copied verbatim. The test
fails on any line where KMiri's model answers differently from QEMU.

- Register-level guests and their tests are generated from one script
  (`gen.py`), so the two cannot differ in what they access: `uart16550`,
  `i8042`, `ioapic`, `lapic`, `hpet`, `pci-virtio-rng` (the PCI host bridge
  and configuration space, the virtio PCI transport and MSI-X, seen through
  an entropy device; `NAME/qemu-args` adds the device to QEMU's machine),
  `riscv-virtio-mmio`.
- Guests that measure behavior over time are written by hand, and so are
  their tests: `pit`, `lapic-timer`, `hpet-timer`. They count interrupts in a
  stretch of time that ends well away from any expected interrupt.

## Running

```
dev/qemu-reference/gen.py .                  # regenerate guests and tests
dev/qemu-reference/common/run.sh NAME        # build NAME's guest, run it on QEMU
cp dev/qemu-reference/NAME/result-qemu-*.txt tests/pass/kmiri/qemu-ref-NAME.stderr
./miri test -- qemu-ref                      # compare (do not bless)
```

`run.sh` needs `gcc` with `-m32` and `qemu-system-x86_64`; it runs
`-machine q35 -accel tcg`, where QEMU uses its user-space device models (the
ones it also uses under KVM with `kernel-irqchip=split`). For a RISC-V guest
(`NAME/machine` says `riscv64-virt`) it needs `clang`, `ld.lld` and
`qemu-system-riscv64`, and runs `-machine virt -bios none` (one hart, no AIA).
`pit/run.sh` is the PIT's own, older script.

## What the results mean

- The files here were written by QEMU 10.2.1.
- A guest sees the machine as the firmware (SeaBIOS) leaves it, which is
  what a kernel sees; where a model's initial state is the firmware's rather
  than the device's reset state, its module documentation says so.
- A passing test says that KMiri and QEMU agree on these accesses, on this
  path. It says nothing about accesses the script does not make. Each model's
  documentation lists what it does not model.

## What the comparison found

Differences between the models and QEMU that these tests showed, all fixed:

| model | difference |
|---|---|
| PIT | modes 4 and 5: QEMU sets the line twice, a tick apart, and the CPU takes one interrupt; the model gave two |
| 16550 UART | the line control register is 0 at reset, not 0x03; the modem control register keeps five bits, not eight |
| i8042 | the mouse does not answer a command it does not know; the model answered "resend" |
| local APIC | the boot CPU's is left enabled by the firmware, with LINT0 and LINT1 set up; offset 0x2f0 is no register of this APIC; an access to an offset that is no register sets a bit in the error status register |
| HPET | when its timers moved to another I/O APIC pin, their earlier interrupts were delivered again on the new pin |
| PCI | the command register keeps five bits (I/O, memory, bus master, SERR, INTx disable); the model kept eight |
| virtio PCI transport | the PCI configuration access capability names BAR 0 until the driver writes one; the model had BAR 4 there |
| virtio MMIO transport | `VendorID` reads "QEMU", not 0; `QueueNumMax` is 1024 for every queue, not the size the device made the queue; a feature selector other than 0 selects the second word of features, not nothing |

No difference was found in the I/O APIC, in the HPET's registers, in the
interrupt counts of the PIT's other modes, the local APIC timer and the HPET,
or in the rest of the PCI configuration space, the virtio common
configuration and the MSI-X table.

## Differences that remain

- HPET: a periodic timer whose comparator is set far behind the counter.
  QEMU and the model then differ in when the first interrupt comes; no
  kernel KMiri runs sets a timer up that way.
- Time. A model's clock is the machine's virtual time (`clock.rs`), which
  advances with the basic blocks the CPUs execute, not with QEMU's clock.
  The tests compare how many interrupts come in a stretch of device time,
  not how long that stretch takes.
