# Checking KMiri's device models against QEMU

KMiri's virtio devices (`src/mirch`) follow QEMU's: the kernels KMiri runs are
developed and tested on QEMU, so QEMU's devices are what their drivers expect.
A model written after reading QEMU's source can still differ from what QEMU
does. This directory holds the programs that find such differences by running
the same accesses on QEMU itself.

## How it works

A reference guest is a small bare-metal program in C, which runs in machine
mode on QEMU's RISC-V `virt` machine. It makes a fixed sequence of accesses to
one device and prints what it observes on the UART, one line per observation
(`name=<hex>`).

For each guest there is a KMiri test, `tests/pass/kmiri/qemu-ref-NAME.rs`,
that makes the same accesses and prints the same lines on standard error. The
expected output of the test (`qemu-ref-NAME.stderr`) is the file the guest
wrote on QEMU (`NAME/result-qemu-<version>.txt`), copied verbatim. The test
fails on any line where KMiri's model answers differently from QEMU.

Guests and tests are generated from one script (`gen.py`), so the two cannot
differ in what they access:

- `riscv-virtio-mmio`: the virtio MMIO transport, on a slot without a device
  and on an entropy device, up to the start of the handshake;
- `riscv-virtio-gpu`: what a driver finds of the virtio GPU before it sets it
  up;
- `riscv-virtio-keyboard`: the same of the virtio keyboard, and its
  configuration space.

## Running

```
python3 dev/qemu-reference/gen.py .          # regenerate guests and tests
bash dev/qemu-reference/common/run.sh NAME   # build NAME's guest, run it on QEMU
cp dev/qemu-reference/NAME/result-qemu-*.txt tests/pass/kmiri/qemu-ref-NAME.stderr
./miri test -- qemu-ref                      # compare (do not bless)
```

`run.sh` needs `clang`, `ld.lld` and `qemu-system-riscv64`, and runs
`-machine virt -bios none`; `NAME/qemu-args` adds the device.

## What the results mean

- The files here were written by QEMU 10.2.1.
- A passing test says that KMiri and QEMU agree on these accesses, on this
  path. It says nothing about accesses the script does not make. Each model's
  documentation lists what it does not model.

## What the comparison found

Differences between the models and QEMU that these tests showed, all fixed:

- `VendorID` reads "QEMU", not 0.
- `QueueNumMax` is 1024 for every queue, not the size the device made the
  queue.
- A feature selector other than 0 selects the second word of features, not
  nothing.

No difference was found in what a driver finds of the virtio GPU, or in the
virtio keyboard (features, queues, every selection of its configuration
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
- A write to the configuration space before the driver has set `DRIVER` in
  the status; `riscv-virtio-keyboard` sets it first, as drivers do.

## Differences that remain

- The virtio block device: QEMU's offers the features `SEG_MAX`, `GEOMETRY`,
  `BLK_SIZE`, `FLUSH`, `TOPOLOGY`, `CONFIG_WCE`, `DISCARD`, `WRITE_ZEROES`,
  `INDIRECT_DESC`, `EVENT_IDX` and `RING_RESET`, and fills the configuration
  that goes with them; the model offers none of them, so a driver uses the
  device in its simplest form.
