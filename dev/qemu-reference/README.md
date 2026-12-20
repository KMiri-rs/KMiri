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
  `unassigned` (addresses and a port where the PC has nothing),
  `riscv-plic`, `riscv-clint`, `riscv-virtio-mmio`, `riscv-pflash`, what a
  driver finds of a virtio device before it sets it up (`pci-virtio-net`,
  `pci-virtio-console`, `pci-virtio-blk`, `riscv-virtio-gpu`), and the
  configuration space of the virtio keyboard on either transport
  (`pci-virtio-keyboard`, `riscv-virtio-keyboard`).
- Guests that measure behavior over time are written by hand, and so are
  their tests: `pit`, `lapic-timer`, `hpet-timer`, `riscv-interrupts`. They
  count interrupts in a stretch of time that ends well away from any expected
  interrupt.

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

- The files here were written by QEMU 10.2.1; those of `pci-virtio-keyboard`
  and `riscv-virtio-keyboard` by Ubuntu's build of it
  (`1:10.2.1+ds-1ubuntu3.4`), on which the guests `riscv-virtio-mmio`,
  `riscv-virtio-gpu`, `pci-virtio-rng` and `pci-virtio-console` wrote the
  same files as here.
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
| virtio network device | on a transport of virtio 1.0 QEMU does not show the legacy `GSO` feature bit; the model showed it |
| virtio console on PCI | 2 MSI-X vectors by default; the model had 32 |
| PLIC | a source is pending from the moment its device asserts its line until it is claimed, also if the line falls before that, and it can become pending again while it is claimed; the model had it pending while the line was high and the source not claimed. The enable bit of source 0 can be written |
| CLINT | `mtimecmp` is 0 as the machine starts, so the timer interrupt is pending until the program moves `mtimecmp`; the model started without a timer interrupt |
| RISC-V interrupts | of several pending interrupts the software interrupt is taken first, then the timer, then the external one; the model took the external one first |
| memory outside RAM (PC) | a load at an address that is neither RAM nor a device's reads 0; the model read all ones, as it does at a port that nothing decodes (where QEMU reads all ones too) |

No difference was found in the I/O APIC, in the HPET's registers, in the
interrupt counts of the PIT's other modes, the local APIC timer and the HPET,
or in the rest of the PCI configuration space, the virtio common
configuration and the MSI-X table, in the CFI flash (erase, program and the
status register), in what a driver finds of the virtio GPU (features,
queues, configuration) and of the block device's queue and capacity, or in
the virtio keyboard (features, queues, every selection of its configuration
space, the device's copy of the space, and the configuration change that a
write makes once the driver has set `DRIVER_OK`).

## Where KMiri reports what QEMU lets pass

QEMU carries out some accesses that the VIRTIO specification does not allow
a driver, or that the transport library of KMiri's models (rust-vmm's)
refuses. KMiri reports them (`src/mirch/rvmm_log.rs`), so the scripts here do
not make them:

- A split virtqueue whose size is not a power of 2 (VIRTIO 1.3, 2.7: "Queue
  Size value is always a power of 2"). Tock's virtio keyboard driver gives
  its event queue 3 entries (`tests/fail/kmiri/virtio-keyboard-queue-size.rs`).
- On the MMIO transport, a write to the configuration space before the
  driver has set `DRIVER` in the status; `riscv-virtio-keyboard` sets it
  first, as drivers do.

## Where QEMU differs from a specification

The models follow QEMU also where QEMU differs from what a specification
says, so that what a kernel does in KMiri is what it does on the machine it
is tested on. The cases these tests showed (QEMU 10.2.1):

- The order of pending machine-mode interrupts. QEMU without the AIA
  extension takes the one with the lowest `mcause` code: software, timer,
  external. The RISC-V privileged specification has external, software,
  timer. A path on which the external interrupt comes in before a pending
  software or timer interrupt is not taken in KMiri.
- The PLIC after a completion. On QEMU a source whose line is still high is
  pending again only when its device asserts the line again (QEMU's devices
  do whenever they work out their line anew); behind the gateway of the PLIC
  specification it is pending again at once. And an assertion that comes
  while the source is claimed is kept, and delivered after the completion
  even if the line has fallen by then. A handler that serves its device
  before it completes the source sees the same on both, except for such an
  interrupt with nothing to do.
- `mtimecmp` as the machine starts. The ACLINT specification leaves it
  unspecified; QEMU has 0.

## Differences that remain

- 16550 UART: with the FIFOs on, data below the trigger level raises the
  character timeout interrupt at once; QEMU raises it four character times
  after the last byte arrived or was read.
- virtio block device: QEMU's offers the features `SEG_MAX`, `GEOMETRY`,
  `BLK_SIZE`, `FLUSH`, `TOPOLOGY`, `CONFIG_WCE`, `DISCARD`, `WRITE_ZEROES`,
  `INDIRECT_DESC`, `EVENT_IDX` and `RING_RESET`, and fills the configuration
  that goes with them; the model offers none of them (`VERSION_1` alone), so
  a driver uses the device in its simplest form. And SeaBIOS, which looks
  for a disk to start from, leaves QEMU's device with the status 0x0b; the
  model's starts at 0 (a driver resets the device first).
- HPET: a periodic timer whose comparator is set far behind the counter.
  QEMU and the model then differ in when the first interrupt comes; no
  kernel KMiri runs sets a timer up that way.
- Time. A model's clock is the machine's virtual time (`clock.rs`), which
  advances with the basic blocks the CPUs execute, not with QEMU's clock.
  The tests compare how many interrupts come in a stretch of device time,
  not how long that stretch takes.
