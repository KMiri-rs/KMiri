PROJ := $(abspath $(dir $(lastword $(MAKEFILE_LIST)))/..)
SYSROOT := $(shell rustc --print sysroot)
MIRI_SYSROOT_REBUILT := /root/.cache/miri

ASTERINAS_TOML := $(PROJ)/tests/asterinas.toml
ASTERINAS_ENV_VARS := OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$(ASTERINAS_TOML) -Zmiri-permissive-provenance -Zmiri-tree-borrows"

define RUN_IRQ_RCU_UAF_TEST
log=$$(mktemp); \
if (cd $(PROJ)/tests/irq-rcu-uaf && $(ASTERINAS_ENV_VARS) cargo osdk miri test) >"$$log" 2>&1; then \
	cat "$$log"; rm -f "$$log"; echo "irq-rcu-uaf unexpectedly completed without aborting"; exit 1; \
fi; \
cat "$$log"; \
if awk '/Undefined Behavior: / && /dangling reference \(use-after-free\)/ { found = 1 } END { exit !found }' "$$log"; then \
	echo "Observed expected RCU use-after-free diagnostic."; rm -f "$$log"; \
else \
	rm -f "$$log"; echo "irq-rcu-uaf failed without the expected use-after-free diagnostic"; exit 1; \
fi
endef

# `vmspace-activate-irq` needs an injected timer interrupt and its control
# injected timer interrupts, so each runs with its own kmiri.toml.
VMSPACE_IRQ_ENV_VARS := OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$(PROJ)/tests/vmspace-activate-irq/kmiri.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows"
VMSPACE_IRQ_CONTROL_ENV_VARS := OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$(PROJ)/tests/vmspace-activate-irq-control/kmiri.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows"

define RUN_VMSPACE_ACTIVATE_IRQ_TEST
log=$$(mktemp); \
if (cd $(PROJ)/tests/vmspace-activate-irq && $(VMSPACE_IRQ_ENV_VARS) cargo osdk miri test) >"$$log" 2>&1; then \
	cat "$$log"; rm -f "$$log"; echo "vmspace-activate-irq unexpectedly completed without aborting"; exit 1; \
fi; \
cat "$$log"; \
if { awk '/Undefined Behavior: / && (/has been freed/ || /strongly protected/) { found = 1 } END { exit !found }' "$$log" || \
     { grep -qF "protected tags must never be Disabled" "$$log" && grep -qF "core::ptr::drop_in_place::<ostd::mm::VmSpace>" "$$log"; }; } && \
   grep -F "ostd::mm::VmSpace::activate" "$$log" >/dev/null; then \
	echo "Observed expected Undefined Behavior in VmSpace::activate."; rm -f "$$log"; \
else \
	rm -f "$$log"; echo "vmspace-activate-irq failed without the expected Undefined Behavior in VmSpace::activate"; exit 1; \
fi
endef

define RUN_VMSPACE_ACTIVATE_IRQ_CONTROL_TEST
cd $(PROJ)/tests/vmspace-activate-irq-control && $(VMSPACE_IRQ_CONTROL_ENV_VARS) cargo osdk miri test
endef

# The SMP tests run with three CPUs, set in `tests/smp-ap-tasks/kmiri.toml`.
SMP_ENV_VARS := OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$(PROJ)/tests/smp-ap-tasks/kmiri.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows"

define RUN_SMP_AP_TASKS_TEST
cd $(PROJ)/tests/smp-ap-tasks && $(SMP_ENV_VARS) cargo osdk miri test
endef

# An AP whose last task returns stops; its boot context is not a leak.
define RUN_SMP_AP_TASK_RETURNS_TEST
cd $(PROJ)/tests/smp-ap-task-returns && $(SMP_ENV_VARS) cargo osdk miri test
endef

SMP_IPI_CALL_ENV_VARS := OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$(PROJ)/tests/smp-ipi-call/kmiri.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows"

define RUN_SMP_IPI_CALL_TEST
cd $(PROJ)/tests/smp-ipi-call && $(SMP_IPI_CALL_ENV_VARS) cargo osdk miri test
endef

SMP_TLB_SHOOTDOWN_ENV_VARS := OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$(PROJ)/tests/smp-tlb-shootdown/kmiri.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows"

define RUN_SMP_TLB_SHOOTDOWN_TEST
cd $(PROJ)/tests/smp-tlb-shootdown && $(SMP_TLB_SHOOTDOWN_ENV_VARS) cargo osdk miri test
endef

SMP_HALT_IDLE_ENV_VARS := OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$(PROJ)/tests/smp-halt-idle/kmiri.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows"

define RUN_SMP_HALT_IDLE_TEST
cd $(PROJ)/tests/smp-halt-idle && $(SMP_HALT_IDLE_ENV_VARS) cargo osdk miri test
endef

# Both sides of the reported race must be the unsynchronized `+= 1` on the
# counter, which the diagnostic quotes once for each side.
define RUN_SMP_DATA_RACE_TEST
log=$$(mktemp); \
if (cd $(PROJ)/tests/smp-data-race && $(SMP_ENV_VARS) cargo osdk miri test) >"$$log" 2>&1; then \
	cat "$$log"; rm -f "$$log"; echo "smp-data-race unexpectedly completed without aborting"; exit 1; \
fi; \
cat "$$log"; \
if grep -q "Undefined Behavior: Data race detected" "$$log" && [ "$$(grep -cF 'unsafe { *COUNTER.0.get() += 1 }' "$$log")" -ge 2 ]; then \
	echo "Observed expected data race on the counter."; rm -f "$$log"; \
else \
	rm -f "$$log"; echo "smp-data-race failed without the expected data race on the counter"; exit 1; \
fi
endef

# A 96 KiB CPU-local variable runs with the larger `cpu_local_size` in the test's
# `kmiri.toml`, and is reported with the size to set under the default 64 KiB.
define RUN_CPU_LOCAL_LARGE_SECTION_TEST
(cd $(PROJ)/tests/cpu-local-large-section && OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$(PROJ)/tests/cpu-local-large-section/kmiri.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows" cargo osdk miri test)
endef

# A fallible atomic load of a never-written word on an untyped frame reads
# uninitialized memory into a `u32`.
define RUN_FRAME_ATOMIC_UNINIT_TEST
log=$$(mktemp); \
if (cd $(PROJ)/tests/frame-atomic-uninit && $(ASTERINAS_ENV_VARS) cargo osdk miri test) >"$$log" 2>&1; then \
	cat "$$log"; rm -f "$$log"; echo "frame-atomic-uninit unexpectedly completed without aborting"; exit 1; \
fi; \
cat "$$log"; \
if grep -q "machine rule violation (frame): .*memory is uninitialized" "$$log" && grep -qF "ostd::arch::mm::util::__atomic_load_fallible" "$$log"; then \
	echo "Observed expected uninitialized read in the fallible atomic load."; rm -f "$$log"; \
else \
	rm -f "$$log"; echo "frame-atomic-uninit failed without the expected uninitialized read"; exit 1; \
fi
endef

# The machine in `tests/ram-size-small/kmiri.toml` has 64 MiB of RAM.
define RUN_RAM_SIZE_SMALL_TEST
(cd $(PROJ)/tests/ram-size-small && OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$(PROJ)/tests/ram-size-small/kmiri.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows" cargo osdk miri test)
endef

# The kernel drives the virtio block device of its own `kmiri.toml` with safe
# code only, and makes it write an immutable static by DMA (Asterinas #3905).
# A control read into DMA memory must succeed first; then KMiri must report the
# device's write to read-only memory, at the MMIO write that notifies the
# device.
define RUN_DMA_IMMUTABLE_STATIC_TEST
log=$$(mktemp); \
if (cd $(PROJ)/tests/dma-immutable-static && OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$(PROJ)/tests/dma-immutable-static/kmiri.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows" cargo osdk miri test) >"$$log" 2>&1; then \
	cat "$$log"; rm -f "$$log"; echo "dma-immutable-static unexpectedly completed without aborting"; exit 1; \
fi; \
cat "$$log"; \
if grep -qF "dma-immutable-static: control ok" "$$log" && grep -qE "Undefined Behavior: writing to alloc[0-9]+ which is read-only" "$$log" && grep -qF "dma_immutable_static::Blk::read_sector" "$$log"; then \
	echo "Observed expected DMA write to an immutable static."; rm -f "$$log"; \
else \
	rm -f "$$log"; echo "dma-immutable-static failed without the expected DMA write to an immutable static"; exit 1; \
fi
endef

# Safe `IoMem<Insensitive>::read_once` with an unsupported 3-byte `PodOnce` type
# reaches `core::hint::unreachable_unchecked` (Asterinas #3894).
# A control 4-byte read/write, of a register of the empty virtio slot in its
# `kmiri.toml`, must succeed first; then KMiri must report entering unreachable
# code through `iomem_podonce_size::kernel_main`.
define RUN_IOMEM_PODONCE_SIZE_TEST
log=$$(mktemp); \
if (cd $(PROJ)/tests/iomem-podonce-size && OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$(PROJ)/tests/iomem-podonce-size/kmiri.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows" cargo osdk miri test) >"$$log" 2>&1; then \
	cat "$$log"; rm -f "$$log"; echo "iomem-podonce-size unexpectedly completed without aborting"; exit 1; \
fi; \
cat "$$log"; \
if grep -qF "iomem-podonce-size: control ok" "$$log" && grep -qF "Undefined Behavior: entering unreachable code" "$$log" && grep -qF "iomem_podonce_size::kernel_main" "$$log"; then \
	echo "Observed expected unreachable_unchecked UB for unsupported PodOnce size."; rm -f "$$log"; \
else \
	rm -f "$$log"; echo "iomem-podonce-size failed without the expected unreachable_unchecked UB"; exit 1; \
fi
endef

# Reclaiming a dropped frame via `Frame::from_unused` must give it KMiri
# backing memory without UB. The test powers off deliberately right after
# printing the value so post-`kernel_main` allocations do not reuse the frame
# still in the global allocator's free pool (asterinas#4295).
define RUN_MEMORY_MAP_HOLE_UNBACKED_TEST
log=$$(mktemp); \
if (cd $(PROJ)/tests/memory-map-hole-unbacked && $(ASTERINAS_ENV_VARS) cargo osdk miri test) >"$$log" 2>&1; then \
	cat "$$log"; rm -f "$$log"; echo "memory-map-hole-unbacked unexpectedly completed without UB"; exit 1; \
fi; \
cat "$$log"; \
if grep -qF "memory-map-hole-unbacked: probing hole" "$$log" && grep -q "Undefined Behavior: memory access failed:.*dangling pointer" "$$log"; then \
	echo "Observed expected dangling/no-memory UB on hole page access."; rm -f "$$log"; \
else \
	rm -f "$$log"; echo "memory-map-hole-unbacked failed without the expected dangling pointer UB"; exit 1; \
fi
endef

# An address with no memory and no device behind it: the volatile read must be
# reported.
define RUN_MMIO_FLOATING_BUS_TEST
log=$$(mktemp); \
if (cd $(PROJ)/tests/mmio-floating-bus && $(ASTERINAS_ENV_VARS) cargo osdk miri test) >"$$log" 2>&1; then \
	cat "$$log"; rm -f "$$log"; echo "mmio-floating-bus unexpectedly completed without aborting"; exit 1; \
fi; \
cat "$$log"; \
if awk '/mmio-floating-bus: reading/ { r = 1 } r && /machine rule violation \(frame\): a volatile read of 4 bytes/ { found = 1 } END { exit !found }' "$$log"; then \
	echo "Observed the expected report of a read where there is no device."; rm -f "$$log"; \
else \
	rm -f "$$log"; echo "mmio-floating-bus failed without the expected report of the read"; exit 1; \
fi
endef

# A read through a freed `Vec` buffer, or a second free of it, must be reported
# as a use-after-free in the test's own code, though the buffer pointer only
# carries the slot's address and the slot may be reused. So must a read of an
# item that went back to its `DynCpuLocalChunk`, and the use of a `CurrentTask`
# whose `Task` the scheduler has moved to another `Arc`.
define RUN_HEAP_UAF_TEST
log=$$(mktemp); \
if (cd $(PROJ)/tests/$(1) && $(ASTERINAS_ENV_VARS) cargo osdk miri test) >"$$log" 2>&1; then \
	cat "$$log"; rm -f "$$log"; echo "$(1) unexpectedly completed without aborting"; exit 1; \
fi; \
cat "$$log"; \
if grep -qE "Undefined Behavior: .*(has been freed|use-after-free)" "$$log" && grep -qF "tests/$(1)/src/lib.rs" "$$log"; then \
	echo "Observed expected use-after-free."; rm -f "$$log"; \
else \
	rm -f "$$log"; echo "$(1) failed without the expected use-after-free"; exit 1; \
fi
endef

# A read through a pointer to one item of a `DynCpuLocalChunk`, one item
# further, must be reported as an access past the end of the item: OSTD tells
# KMiri about every item that the chunk hands out, so an item is an allocation
# of its own though the frames of the chunk are one piece of memory. A control
# read of the item itself must succeed first.
define RUN_DYN_CPU_LOCAL_ITEM_OOB_TEST
log=$$(mktemp); \
if (cd $(PROJ)/tests/dyn-cpu-local-item-oob && $(ASTERINAS_ENV_VARS) cargo osdk miri test) >"$$log" 2>&1; then \
	cat "$$log"; rm -f "$$log"; echo "dyn-cpu-local-item-oob unexpectedly completed without aborting"; exit 1; \
fi; \
cat "$$log"; \
if grep -qF "dyn-cpu-local-item-oob: control ok" "$$log" && grep -q "Undefined Behavior: memory access failed: attempting to access 8 bytes, but got .* which is at or beyond the end of the allocation of size 8 bytes" "$$log" && grep -qF "tests/dyn-cpu-local-item-oob/src/lib.rs" "$$log"; then \
	echo "Observed expected read past the end of the item."; rm -f "$$log"; \
else \
	rm -f "$$log"; echo "dyn-cpu-local-item-oob failed without the expected read past the end of the item"; exit 1; \
fi
endef

define RUN_FRAME_FROM_UNUSED_TEST
log=$$(mktemp); rc=0; \
(cd $(PROJ)/tests/frame-from-unused && $(ASTERINAS_ENV_VARS) cargo osdk miri test) >"$$log" 2>&1 || rc=$$?; \
cat "$$log"; \
if grep -qF "frame-from-unused: val=0xa5" "$$log" && [ "$$rc" = 0 ] && ! grep -q "Undefined Behavior:" "$$log"; then \
	echo "Observed expected frame-from-unused output and clean poweroff without UB."; rm -f "$$log"; \
else \
	rm -f "$$log"; echo "frame-from-unused failed"; exit 1; \
fi
endef

# Runs the ktests of tests/ktest-runner through tool/ktest-sweep.py and checks
# that each one gets the expected result, including the test after the one that
# hits Undefined Behavior.

# `ostd::task::scheduler::kernel_task_entry` is an internal cfg(miri) thread
# entry point and must not be callable from outside `ostd`.
# Panicking inside a timer IRQ callback crosses `extern "sysv64" fn trap_handler`
# (nounwind), so `osdk-test-kernel` must abort with `panic_cannot_unwind` instead
# of looping forever in `begin_panic`.
define RUN_IRQ_NOUNWIND_PANIC_TEST
log=$$(mktemp); \
if (cd $(PROJ)/tests/irq-nounwind-panic && OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$(PROJ)/tests/irq-nounwind-panic/kmiri.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows" timeout -k 10s 180s cargo osdk miri test) >"$$log" 2>&1; then \
	cat "$$log"; rm -f "$$log"; echo "irq-nounwind-panic unexpectedly succeeded"; exit 1; \
fi; \
cat "$$log"; \
if grep -qF "panic in a function that cannot unwind" "$$log" && grep -qF "A non-unwinding panic occurred" "$$log"; then \
	echo "Observed expected non-unwinding panic termination."; rm -f "$$log"; \
else \
	rm -f "$$log"; echo "irq-nounwind-panic failed without the expected non-unwinding panic message"; exit 1; \
fi
endef

define RUN_KTEST_RUNNER_TEST
out=$$(mktemp -d); \
(cd $(PROJ)/tests/ktest-runner && $(ASTERINAS_ENV_VARS) python3 $(PROJ)/tool/ktest-sweep.py . "$$out") || true; \
got=$$(awk -F'\t' '{ sub(/.*::/, "", $$1); print $$1 " " $$2 }' "$$out/ledger.tsv" | sort | tr '\n' ' '); \
want="a_passes ok b_fails FAILED c_use_after_free ABORT d_passes_after_ub ok "; \
if [ "$$got" = "$$want" ] && grep -q "has been freed" "$$out/ledger.tsv"; then \
	echo "ktest-runner: PASS"; \
else \
	echo "ktest-runner: FAIL: got '$$got', want '$$want'"; cat "$$out/ledger.tsv"; exit 1; \
fi
endef

# `make install` installs the build that tests and measurements use: optimized, without the
# internal assertions of the interpreter, but with overflow checks (`[profile.release]` in
# Cargo.toml). `make install DEBUG=--debug` installs the one with the assertions, which
# `./miri test` always uses; it is about 20% slower.
DEBUG :=

.PHONY: install
install:
	[ -d "$(MIRI_SYSROOT_REBUILT)" ] && MIRI_SYSROOT="$(MIRI_SYSROOT_REBUILT)" || MIRI_SYSROOT="$(SYSROOT)"; \
	export MIRI_SYSROOT; \
	cd $(PROJ)/kmiri && ./miri install $(DEBUG) && \
	cd $(PROJ)/kmiri-helper && cargo install --path .

.PHONY: install-osdk
install-osdk:
	cd $(PROJ)/asterinas && OSDK_LOCAL_DEV=1 make install_osdk

.PHONY: asterinas
ASTERINAS_TEST := init
ifeq ($(ASTERINAS_TEST),irq-rcu-uaf)
asterinas: install install-osdk
	$(RUN_IRQ_RCU_UAF_TEST)

else ifeq ($(ASTERINAS_TEST),vmspace-activate-irq)
asterinas: install install-osdk
	$(RUN_VMSPACE_ACTIVATE_IRQ_TEST)

else ifeq ($(ASTERINAS_TEST),vmspace-activate-irq-control)
asterinas: install install-osdk
	$(RUN_VMSPACE_ACTIVATE_IRQ_CONTROL_TEST)

else ifeq ($(ASTERINAS_TEST),smp-ap-tasks)
asterinas: install install-osdk
	$(RUN_SMP_AP_TASKS_TEST)

else ifeq ($(ASTERINAS_TEST),smp-ipi-call)
asterinas: install install-osdk
	$(RUN_SMP_IPI_CALL_TEST)

else ifeq ($(ASTERINAS_TEST),smp-tlb-shootdown)
asterinas: install install-osdk
	$(RUN_SMP_TLB_SHOOTDOWN_TEST)

else ifeq ($(ASTERINAS_TEST),smp-halt-idle)
asterinas: install install-osdk
	$(RUN_SMP_HALT_IDLE_TEST)

else ifeq ($(ASTERINAS_TEST),smp-data-race)
asterinas: install install-osdk
	$(RUN_SMP_DATA_RACE_TEST)

else
asterinas: install install-osdk
	echo $(ASTERINAS_TEST)
	cd $(PROJ)/tests/$(ASTERINAS_TEST) && \
		$(ASTERINAS_ENV_VARS) cargo osdk miri test
endif

# The same as dma-immutable-static with a device that completes requests on its
# own, later, and raises its interrupt, which the driver waits
# for. The control read must complete through the interrupt; then KMiri
# must report the device's write to read-only memory when the device acts, at
# the code the CPU runs while it waits, and say that the device made it.
define RUN_DMA_IMMUTABLE_STATIC_IRQ_TEST
log=$$(mktemp); \
if (cd $(PROJ)/tests/dma-immutable-static-irq && OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$(PROJ)/tests/dma-immutable-static-irq/kmiri.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows" cargo osdk miri test) >"$$log" 2>&1; then \
	cat "$$log"; rm -f "$$log"; echo "dma-immutable-static-irq unexpectedly completed without aborting"; exit 1; \
fi; \
cat "$$log"; \
if grep -qF "dma-immutable-static-irq: control ok" "$$log" && grep -qE "Undefined Behavior: writing to alloc[0-9]+ which is read-only" "$$log" && grep -qF "acting on its own when its time came" "$$log" && grep -qF "dma_immutable_static_irq::Blk::read_sector" "$$log"; then \
	echo "Observed expected DMA write to an immutable static by the device on its own."; rm -f "$$log"; \
else \
	rm -f "$$log"; echo "dma-immutable-static-irq failed without the expected DMA write to an immutable static"; exit 1; \
fi
endef

# The kernel drives the virtio block device of its own `kmiri.toml` with safe
# code only. It drops a DMA buffer, keeps the address, and gets the frame again
# as memory of its own; a read request with the data buffer at that address
# makes the device write the frame. A control read into DMA memory must
# succeed first; then KMiri must report the device's write to memory that the
# kernel has taken back from devices (`kern_miri_dma_unmap`), at the MMIO write
# that notifies the device. No rule of Rust sees that write.
define RUN_DMA_STALE_BUFFER_TEST
log=$$(mktemp); \
if (cd $(PROJ)/tests/dma-stale-buffer && OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$(PROJ)/tests/dma-stale-buffer/kmiri.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows" cargo osdk miri test) >"$$log" 2>&1; then \
	cat "$$log"; rm -f "$$log"; echo "dma-stale-buffer unexpectedly completed without aborting"; exit 1; \
fi; \
cat "$$log"; \
if grep -qF "dma-stale-buffer: control ok" "$$log" && grep -q "machine rule violation (dma): a device wrote .* but the kernel has not handed the byte at .* to devices to write" "$$log" && grep -qF "dma_stale_buffer::Blk::read_sector" "$$log"; then \
	echo "Observed expected DMA write to a buffer the kernel has taken back."; rm -f "$$log"; \
else \
	rm -f "$$log"; echo "dma-stale-buffer failed without the expected DMA write to memory not handed to devices"; exit 1; \
fi
endef

# A kernel that ends well powers off with exit code 0, which is then the exit
# status of the run; one that ends in a panic, with 2, which cargo reports.

# Asterinas' own virtio block driver finds the device of `kmiri.toml` and reads
# a block through its interrupt.
define RUN_VIRTIO_BLK_MICROVM_TEST
log=$$(mktemp); rc=0; \
(cd $(PROJ)/tests/virtio-blk-microvm && OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$(PROJ)/tests/virtio-blk-microvm/kmiri.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows" cargo osdk miri test) >"$$log" 2>&1 || rc=$$?; \
cat "$$log"; \
if grep -qF "virtio-blk-microvm: read ok" "$$log" && [ "$$rc" = 0 ]; then \
	echo "Observed the read completing through the device's interrupt."; rm -f "$$log"; \
else \
	rm -f "$$log"; echo "virtio-blk-microvm failed to read through the device's interrupt"; exit 1; \
fi
endef

# Asterinas' virtio entropy driver: the device interrupts when it has filled the
# buffer, and the driver returns random bytes.
define RUN_VIRTIO_RNG_Q35_TEST
log=$$(mktemp); rc=0; \
(cd $(PROJ)/tests/virtio-rng-q35 && OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$(PROJ)/tests/virtio-rng-q35/kmiri.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows" cargo osdk miri test) >"$$log" 2>&1 || rc=$$?; \
cat "$$log"; \
if grep -qF "virtio-rng-q35: read ok" "$$log" && [ "$$rc" = 0 ]; then \
	echo "Observed the entropy read completing through the device's interrupt."; rm -f "$$log"; \
else \
	rm -f "$$log"; echo "virtio-rng-q35 failed to read entropy through the device's interrupt"; exit 1; \
fi
endef

# Asterinas' virtio console driver: what it sends reaches the output, and the
# device's input reaches its callback through the device's interrupt.
define RUN_VIRTIO_CONSOLE_Q35_TEST
log=$$(mktemp); rc=0; \
(cd $(PROJ)/tests/virtio-console-q35 && OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$(PROJ)/tests/virtio-console-q35/kmiri.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows" cargo osdk miri test) >"$$log" 2>&1 || rc=$$?; \
cat "$$log"; \
if grep -qF "sent through the virtio console" "$$log" && grep -qF "virtio-console-q35: received ok" "$$log" && [ "$$rc" = 0 ]; then \
	echo "Observed the console's output, and its input arriving through the device's interrupt."; rm -f "$$log"; \
else \
	rm -f "$$log"; echo "virtio-console-q35 failed to send or to receive through the virtio console"; exit 1; \
fi
endef

# Asterinas' virtio network driver: the frames it sends come back from the
# device, which announces them through its interrupt.
define RUN_VIRTIO_NET_Q35_TEST
log=$$(mktemp); rc=0; \
(cd $(PROJ)/tests/virtio-net-q35 && OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$(PROJ)/tests/virtio-net-q35/kmiri.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows" cargo osdk miri test) >"$$log" 2>&1 || rc=$$?; \
cat "$$log"; \
if grep -qF "virtio-net-q35: sent" "$$log" && grep -qF "virtio-net-q35: received ok" "$$log" && [ "$$rc" = 0 ]; then \
	echo "Observed the frames sent coming back through the device's interrupt."; rm -f "$$log"; \
else \
	rm -f "$$log"; echo "virtio-net-q35 failed to send or to receive through the virtio network device"; exit 1; \
fi
endef

# Asterinas' virtio input driver: the keys the keyboard sends reach a handler of
# the input subsystem through the device's interrupt.
define RUN_VIRTIO_KEYBOARD_Q35_TEST
log=$$(mktemp); rc=0; \
(cd $(PROJ)/tests/virtio-keyboard-q35 && OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$(PROJ)/tests/virtio-keyboard-q35/kmiri.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows" cargo osdk miri test) >"$$log" 2>&1 || rc=$$?; \
cat "$$log"; \
if grep -qF "virtio-keyboard-q35: received ok" "$$log" && [ "$$rc" = 0 ]; then \
	echo "Observed the keys arriving through the device's interrupt."; rm -f "$$log"; \
else \
	rm -f "$$log"; echo "virtio-keyboard-q35 failed to receive the keys of the virtio keyboard"; exit 1; \
fi
endef

# Asterinas' full kernel (asterinas/kernel) with the system-call script of
# tests/asterinas-user/kmiri.toml as its init process (init.c is the same
# program, built natively, for the initramfs that the kernel loads), built as
# `cargo osdk run` builds it (`--run`: no `cfg(ktest)`, no test runner): every step
# returns what the script expects, the timer interrupt injected while the
# program runs in user mode arrives there (during step 6) and traps out
# of it, and the kernel sees the init process exit with code 0, after which it
# panics and powers off, as natively.
define RUN_ASTERINAS_USER_TEST
log=$$(mktemp); t=$(PROJ)/tests/asterinas-user; \
gcc -static -nostdlib -O1 -fno-stack-protector -o $$t/init $$t/init.c && python3 $$t/mkcpio.py $$t/initrd.cpio init=$$t/init || exit 1; \
rc=0; (cd $(PROJ)/asterinas/kernel && CARGO_TARGET_DIR=$$t/target OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$$t/kmiri.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows" cargo osdk miri --run) >"$$log" 2>&1 || rc=$$?; \
cat "$$log"; \
if grep -qF "[kmiri user] step 22: syscall 231(0x0)" "$$log" && grep -qF "The init process terminates with code 0" "$$log" && [ "$$rc" = 2 ] && ! grep -qF "Undefined Behavior" "$$log" && \
	awk '/\[kmiri user\] step 5: returned/ { r = 1; next } r && /action=delivered source=timer / { d = 1 } /\[kmiri user\] step 6: ran for/ { s = 1; exit } END { exit !(d && s) }' "$$log"; then \
	echo "Observed the init script running to exit_group(0), with a timer interrupt in user mode."; rm -f "$$log"; \
else \
	rm -f "$$log"; echo "asterinas-user failed to run its init script to exit_group(0) with a timer interrupt in user mode"; exit 1; \
fi
endef

# The same kernel, whose init process forks (tests/asterinas-user-fork): the
# child starts where the fork returns 0 in it and takes the steps that the step
# of the fork names, its write to the page it shares with the parent is a
# copy-on-write fault, it exits with code 3, and the parent, which waited for
# it, exits with code 0.
define RUN_ASTERINAS_USER_FORK_TEST
log=$$(mktemp); t=$(PROJ)/tests/asterinas-user-fork; \
gcc -static -nostdlib -O1 -fno-stack-protector -o $$t/init $$t/init.c && python3 $(PROJ)/tests/asterinas-user/mkcpio.py $$t/initrd.cpio init=$$t/init || exit 1; \
rc=0; (cd $(PROJ)/asterinas/kernel && CARGO_TARGET_DIR=$$t/target OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$$t/kmiri.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows" cargo osdk miri --run) >"$$log" 2>&1 || rc=$$?; \
cat "$$log"; \
if grep -qF "[kmiri user] worker[1] starts: the child of step 4" "$$log" && grep -q "^\[kmiri user\] worker\[1\] step 1: page fault at 0x[0-9a-f]* (write, present)" "$$log" && \
	grep -qF "[kmiri user] worker[1] step 4: syscall 231(0x3)" "$$log" && grep -qF "[kmiri user] step 8: returned 2" "$$log" && grep -qF "[kmiri user] step 10: syscall 231(0x0)" "$$log" && \
	grep -qF "The init process terminates with code 0" "$$log" && [ "$$rc" = 2 ] && ! grep -qF "Undefined Behavior" "$$log"; then \
	echo "Observed the init process forking, and parent and child running their steps to the end."; rm -f "$$log"; \
else \
	rm -f "$$log"; echo "asterinas-user-fork failed to run the steps of the parent and of the forked child to the end"; exit 1; \
fi
endef

# The same kernel, whose init process forks a child that replaces itself with
# /worker (`execve`; tests/asterinas-user-exec): the kernel resumes the child
# at the entry point of that binary, where the program that the config gives
# for that entry starts; it exits with code 7, and the parent, which waited
# for it, exits with code 0.
define RUN_ASTERINAS_USER_EXEC_TEST
log=$$(mktemp); t=$(PROJ)/tests/asterinas-user-exec; f="-static -nostdlib -O1 -fno-stack-protector -fno-pie -no-pie"; \
gcc $$f -o $$t/init $$t/init.c && gcc $$f -Wl,-Ttext=0x801000 -o $$t/worker $$t/worker.c && \
	[ "$$(readelf -h $$t/worker | awk '/Entry point/ { print $$4 }')" = 0x801000 ] && \
	python3 $(PROJ)/tests/asterinas-user/mkcpio.py $$t/initrd.cpio init=$$t/init worker=$$t/worker || exit 1; \
rc=0; (cd $(PROJ)/asterinas/kernel && CARGO_TARGET_DIR=$$t/target OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$$t/kmiri.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows" cargo osdk miri --run) >"$$log" 2>&1 || rc=$$?; \
cat "$$log"; \
if grep -qF "[kmiri user] execer[1] step 0: syscall 59(" "$$log" && \
	awk '/\[kmiri user\] execer\[1\] step 0: syscall 59\(/ { e = 1; next } e && /\[kmiri user\] program 1 starts/ { s = 1 } s && /\[kmiri user\] program 1 step 4: syscall 231\(0x7\)/ { x = 1 } END { exit !(s && x) }' "$$log" && \
	grep -qF "[kmiri user] program 0 step 4: returned 2" "$$log" && grep -qF "[kmiri user] program 0 step 6: syscall 231(0x0)" "$$log" && \
	grep -qF "The init process terminates with code 0" "$$log" && [ "$$rc" = 2 ] && ! grep -qF "Undefined Behavior" "$$log"; then \
	echo "Observed the forked child replacing itself with /worker, whose steps ran to its exit."; rm -f "$$log"; \
else \
	rm -f "$$log"; echo "asterinas-user-exec failed to run the steps of the program that the child replaced itself with"; exit 1; \
fi
endef

# The same kernel, whose init process creates a thread that talks to it only
# through the kernel (tests/asterinas-user-thread): the thread starts where
# the clone returns 0 in it and takes the steps that the step of the clone
# names; it writes into a pipe and exits alone, and the init process reads
# the bytes, joins it on the futex of the thread id that the kernel clears,
# and exits with code 0. The output of the run stays in the test's kmiri.log.
define RUN_ASTERINAS_USER_THREAD_TEST
t=$(PROJ)/tests/asterinas-user-thread; log=$$t/kmiri.log; f="-static -nostdlib -O1 -fno-stack-protector -fno-pie -no-pie"; \
gcc $$f -o $$t/init $$t/init.c && python3 $(PROJ)/tests/asterinas-user/mkcpio.py $$t/initrd.cpio init=$$t/init || exit 1; \
rc=0; (cd $(PROJ)/asterinas/kernel && CARGO_TARGET_DIR=$$t/target OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$$t/kmiri.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows" cargo osdk miri --run) >"$$log" 2>&1 || rc=$$?; \
cat "$$log"; \
if grep -qF "[kmiri user] t[1] starts: the child of step 6" "$$log" && grep -qF "[kmiri user] t[1] step 2: syscall 60(0x0)" "$$log" && \
	grep -qF "[kmiri user] step 10: syscall 231(0x0)" "$$log" && \
	grep -qF "The init process terminates with code 0" "$$log" && [ "$$rc" = 2 ] && ! grep -qF "Undefined Behavior" "$$log"; then \
	echo "Observed the thread running its steps to its exit, and the init process joining it."; \
else \
	echo "asterinas-user-thread failed to run the steps of the thread and of its parent to the end"; exit 1; \
fi
endef

# The same kernel, whose init process has signal handlers
# (tests/asterinas-user-signal): the kernel calls the handler of SIGUSR1
# before kill returns, and that of SIGUSR2 in the middle of a blocking read,
# which it then restarts; each handler takes its steps and returns to the
# restorer, whose rt_sigreturn resumes the program; a child woken from a
# futex exits with code 5, and the init process with code 0. The output of
# the run stays in the test's kmiri.log.
define RUN_ASTERINAS_USER_SIGNAL_TEST
t=$(PROJ)/tests/asterinas-user-signal; log=$$t/kmiri.log; f="-static -nostdlib -O1 -fno-stack-protector -fno-pie -no-pie"; \
gcc $$f -o $$t/init $$t/init.c && python3 $(PROJ)/tests/asterinas-user/mkcpio.py $$t/initrd.cpio init=$$t/init || exit 1; \
rc=0; (cd $(PROJ)/asterinas/kernel && CARGO_TARGET_DIR=$$t/target OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$$t/kmiri.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows" cargo osdk miri --run) >"$$log" 2>&1 || rc=$$?; \
cat "$$log"; \
if grep -q "^\[kmiri user\] restorer\[[0-9]*\] starts: on_usr1\[[0-9]*\] returns to it" "$$log" && \
	grep -q "^\[kmiri user\] restorer\[[0-9]*\] starts: on_usr2\[[0-9]*\] returns to it" "$$log" && \
	grep -qF "[kmiri user] step 21: the kernel restarts the system call" "$$log" && \
	grep -q "^\[kmiri user\] waiter\[[0-9]*\] step 1: syscall 231(0x5)" "$$log" && grep -qF "[kmiri user] step 32: syscall 231(0x0)" "$$log" && \
	grep -qF "The init process terminates with code 0" "$$log" && [ "$$rc" = 2 ] && ! grep -qF "Undefined Behavior" "$$log"; then \
	echo "Observed the kernel calling both signal handlers, their return through rt_sigreturn, and the restarted read."; \
else \
	echo "asterinas-user-signal failed to run the steps of the program and of its signal handlers to the end"; exit 1; \
fi
endef

# The device tests again on a machine that translates the addresses that devices
# use (`dma_translation`, an IOMMU): each test's `translation.toml`. The device
# reaches only what the kernel maps for it, at device addresses that the kernel
# chooses, so its driver has to accept VIRTIO_F_ACCESS_PLATFORM. They build into
# directories of their own, to run next to the tests they repeat.

# Asterinas' virtio drivers work as without translation. $(1) is the test, $(2)
# a line of its output that says so.
define RUN_VIRTIO_TRANSLATION_TEST
log=$$(mktemp); rc=0; \
(cd $(PROJ)/tests/$(1) && CARGO_TARGET_DIR=$(PROJ)/tests/$(1)/target-translation OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$(PROJ)/tests/$(1)/translation.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows" cargo osdk miri test) >"$$log" 2>&1 || rc=$$?; \
cat "$$log"; \
if grep -qF "$(2)" "$$log" && [ "$$rc" = 0 ]; then \
	echo "Observed $(1) with address translation for devices."; rm -f "$$log"; \
else \
	rm -f "$$log"; echo "$(1) failed with address translation for devices"; exit 1; \
fi
endef

# The device is given an address that the kernel did not map for it. The control
# request must succeed first; then the machine blocks the access, which is no
# undefined behavior, and KMiri says so. $(1) is the test.
define RUN_DMA_BLOCKED_TRANSLATION_TEST
log=$$(mktemp); \
if (cd $(PROJ)/tests/$(1) && CARGO_TARGET_DIR=$(PROJ)/tests/$(1)/target-translation OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$(PROJ)/tests/$(1)/translation.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows" cargo osdk miri test) >"$$log" 2>&1; then \
	cat "$$log"; rm -f "$$log"; echo "$(1) unexpectedly completed with address translation for devices"; exit 1; \
fi; \
cat "$$log"; \
if sed -n '/$(1): control ok/,$$p' "$$log" | grep -q "^error: machine rule violation (dma): a device tried to write" && ! grep -qF "Undefined Behavior" "$$log"; then \
	echo "Observed address translation blocking the device's write in $(1)."; rm -f "$$log"; \
else \
	rm -f "$$log"; echo "$(1) failed without address translation blocking the device's write"; exit 1; \
fi
endef

ASTERINAS_TESTS := init frame-realloc frame-from-unused memory-map-hole memory-map-hole-unbacked page-table-realloc segment-zeroed \
                   task-switch-back task-exit-last task-exit-with-runnable \
                   task-moved-current task-moved-current-control \
                   irq-simulation irq-trap-path irq-nested-bottom-half irq-rcu-uaf \
                   irq-rcu-uaf-lifo heap-box-drop \
                   heap-vec-raw-uaf heap-vec-raw-uaf-reused heap-vec-double-free \
                   vmspace-activate-irq vmspace-activate-irq-control \
                   smp-ap-tasks smp-ap-task-returns smp-data-race \
                   smp-ipi-call smp-tlb-shootdown smp-tlb-stale-read smp-halt-idle smp-vmspace-per-cpu \
                   cpu-local-large-section \
                   frame-atomic-fallible frame-atomic-uninit dma-kva-reuse \
                   segment-wrapped-size \
                   ram-size-small \
                   mmio-floating-bus \
                   dyn-cpu-local dyn-cpu-local-item-oob dyn-cpu-local-item-uaf \
                   dma-immutable-static \
                   dma-immutable-static-irq \
                   dma-stale-buffer \
                   virtio-blk-microvm \
                   virtio-rng-q35 \
                   virtio-console-q35 \
                   virtio-net-q35 \
                   virtio-keyboard-q35 \
                   dma-immutable-static-translation \
                   dma-immutable-static-irq-translation \
                   dma-stale-buffer-translation \
                   virtio-blk-microvm-translation \
                   virtio-rng-q35-translation \
                   virtio-console-q35-translation \
                   virtio-net-q35-translation \
                   virtio-keyboard-q35-translation \
                   iomem-podonce-size \
                   task-stack-reuse \
                   task-stack-parked task-stack-freed-uaf power-off \
                   cpu-local-overaligned \
                   task-double-run \
                   irq-nounwind-panic \
                   asterinas-user \
                   asterinas-user-fork \
                   asterinas-user-exec \
                   asterinas-user-thread \
                   asterinas-user-signal
.PHONY: asterinas-test-all
asterinas-test-all: install install-osdk
	set -eu; \
	for test in $(ASTERINAS_TESTS); do \
		echo "Running test: $${test}"; \
		if [ "$${test}" = irq-rcu-uaf ]; then \
			$(RUN_IRQ_RCU_UAF_TEST); \
		elif [ "$${test}" = vmspace-activate-irq ]; then \
			$(RUN_VMSPACE_ACTIVATE_IRQ_TEST); \
		elif [ "$${test}" = vmspace-activate-irq-control ]; then \
			($(RUN_VMSPACE_ACTIVATE_IRQ_CONTROL_TEST)); \
		elif [ "$${test}" = irq-trap-path ] || [ "$${test}" = irq-nested-bottom-half ] || [ "$${test}" = irq-simulation ] || [ "$${test}" = task-double-run ] || [ "$${test}" = smp-vmspace-per-cpu ] || [ "$${test}" = smp-tlb-stale-read ]; then \
			(cd $(PROJ)/tests/$${test} && OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$(PROJ)/tests/$${test}/kmiri.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows" cargo osdk miri test); \
		elif [ "$${test}" = smp-ap-tasks ]; then \
			($(RUN_SMP_AP_TASKS_TEST)); \
		elif [ "$${test}" = smp-ap-task-returns ]; then \
			($(RUN_SMP_AP_TASK_RETURNS_TEST)); \
		elif [ "$${test}" = smp-ipi-call ]; then \
			($(RUN_SMP_IPI_CALL_TEST)); \
		elif [ "$${test}" = smp-tlb-shootdown ]; then \
			($(RUN_SMP_TLB_SHOOTDOWN_TEST)); \
		elif [ "$${test}" = smp-halt-idle ]; then \
			($(RUN_SMP_HALT_IDLE_TEST)); \
		elif [ "$${test}" = smp-data-race ]; then \
			$(RUN_SMP_DATA_RACE_TEST); \
		elif [ "$${test}" = cpu-local-large-section ]; then \
			$(RUN_CPU_LOCAL_LARGE_SECTION_TEST); \
		elif [ "$${test}" = frame-atomic-uninit ]; then \
			$(RUN_FRAME_ATOMIC_UNINIT_TEST); \
		elif [ "$${test}" = ram-size-small ]; then \
			$(RUN_RAM_SIZE_SMALL_TEST); \
		elif [ "$${test}" = dma-immutable-static ]; then \
			$(RUN_DMA_IMMUTABLE_STATIC_TEST); \
		elif [ "$${test}" = dma-immutable-static-irq ]; then \
			$(RUN_DMA_IMMUTABLE_STATIC_IRQ_TEST); \
		elif [ "$${test}" = dma-stale-buffer ]; then \
			$(RUN_DMA_STALE_BUFFER_TEST); \
		elif [ "$${test}" = virtio-blk-microvm ]; then \
			$(RUN_VIRTIO_BLK_MICROVM_TEST); \
		elif [ "$${test}" = virtio-rng-q35 ]; then \
			$(RUN_VIRTIO_RNG_Q35_TEST); \
		elif [ "$${test}" = virtio-console-q35 ]; then \
			$(RUN_VIRTIO_CONSOLE_Q35_TEST); \
		elif [ "$${test}" = virtio-net-q35 ]; then \
			$(RUN_VIRTIO_NET_Q35_TEST); \
		elif [ "$${test}" = virtio-keyboard-q35 ]; then \
			$(RUN_VIRTIO_KEYBOARD_Q35_TEST); \
		elif [ "$${test}" = virtio-blk-microvm-translation ]; then \
			$(call RUN_VIRTIO_TRANSLATION_TEST,virtio-blk-microvm,virtio-blk-microvm: read ok); \
		elif [ "$${test}" = virtio-rng-q35-translation ]; then \
			$(call RUN_VIRTIO_TRANSLATION_TEST,virtio-rng-q35,virtio-rng-q35: read ok); \
		elif [ "$${test}" = virtio-console-q35-translation ]; then \
			$(call RUN_VIRTIO_TRANSLATION_TEST,virtio-console-q35,virtio-console-q35: received ok); \
		elif [ "$${test}" = virtio-net-q35-translation ]; then \
			$(call RUN_VIRTIO_TRANSLATION_TEST,virtio-net-q35,virtio-net-q35: received ok); \
		elif [ "$${test}" = virtio-keyboard-q35-translation ]; then \
			$(call RUN_VIRTIO_TRANSLATION_TEST,virtio-keyboard-q35,virtio-keyboard-q35: received ok); \
		elif [ "$${test}" = dma-immutable-static-translation ]; then \
			$(call RUN_DMA_BLOCKED_TRANSLATION_TEST,dma-immutable-static); \
		elif [ "$${test}" = dma-immutable-static-irq-translation ]; then \
			$(call RUN_DMA_BLOCKED_TRANSLATION_TEST,dma-immutable-static-irq); \
		elif [ "$${test}" = dma-stale-buffer-translation ]; then \
			$(call RUN_DMA_BLOCKED_TRANSLATION_TEST,dma-stale-buffer); \
		elif [ "$${test}" = asterinas-user ]; then \
			$(RUN_ASTERINAS_USER_TEST); \
		elif [ "$${test}" = asterinas-user-fork ]; then \
			$(RUN_ASTERINAS_USER_FORK_TEST); \
		elif [ "$${test}" = asterinas-user-exec ]; then \
			$(RUN_ASTERINAS_USER_EXEC_TEST); \
		elif [ "$${test}" = asterinas-user-thread ]; then \
			$(RUN_ASTERINAS_USER_THREAD_TEST); \
		elif [ "$${test}" = asterinas-user-signal ]; then \
			$(RUN_ASTERINAS_USER_SIGNAL_TEST); \
		elif [ "$${test}" = iomem-podonce-size ]; then \
			$(RUN_IOMEM_PODONCE_SIZE_TEST); \
		elif [ "$${test}" = irq-nounwind-panic ]; then \
			$(RUN_IRQ_NOUNWIND_PANIC_TEST); \
		elif [ "$${test}" = frame-from-unused ]; then \
			$(RUN_FRAME_FROM_UNUSED_TEST); \
		elif [ "$${test}" = mmio-floating-bus ]; then \
			$(RUN_MMIO_FLOATING_BUS_TEST); \
		elif [ "$${test}" = memory-map-hole-unbacked ]; then \
			$(RUN_MEMORY_MAP_HOLE_UNBACKED_TEST); \
		elif [ "$${test}" = heap-vec-raw-uaf ] || [ "$${test}" = heap-vec-raw-uaf-reused ] || [ "$${test}" = heap-vec-double-free ] || [ "$${test}" = task-stack-freed-uaf ] || [ "$${test}" = dyn-cpu-local-item-uaf ] || [ "$${test}" = task-moved-current ]; then \
			$(call RUN_HEAP_UAF_TEST,$${test}); \
		elif [ "$${test}" = dyn-cpu-local-item-oob ]; then \
			$(RUN_DYN_CPU_LOCAL_ITEM_OOB_TEST); \
		else \
			(cd $(PROJ)/tests/$${test} && $(ASTERINAS_ENV_VARS) cargo osdk miri test); \
		fi; \
	done
	$(RUN_KTEST_RUNNER_TEST)

.PHONY: asterinas-ktest-runner
asterinas-ktest-runner: install install-osdk
	$(RUN_KTEST_RUNNER_TEST)

TOCK_BOARD := $(PROJ)/tock/boards/qemu_rv64_virt
.PHONY: tock
tock: install
	cd $(TOCK_BOARD) && \
		MIRIFLAGS="-Zkmiri-toml=$(TOCK_BOARD)/kmiri.toml" \
		MIRI_SYSROOT="$(SYSROOT)" \
		cargo miri run --target riscv64imac-unknown-none-elf

# Run the x-kernel KMiri boot and allocator checks. Set X_KERNEL_MODE=uaf to
# run the expected use-after-free diagnostic case instead.
X_KERNEL_RUNNER := $(PROJ)/x-kernel/boot/kmiri/run.sh
X_KERNEL_MODE ?= test
.PHONY: x-kernel
x-kernel:
	$(X_KERNEL_RUNNER) $(X_KERNEL_MODE)

# Boot ArceOS, or use TEST=list / TEST=task-sleep to select kernel tests.
ARCEOS_BOARD := $(PROJ)/tgoskits/os/arceos/kmiri
.PHONY: arceos
arceos: export ARCEOS_MODE ?= run
arceos:
	@cd "$(ARCEOS_BOARD)" || exit 1; \
	if [ -n "$$TEST" ]; then \
		exec ./suite.sh "$$TEST"; \
	fi; \
	case "$$ARCEOS_MODE" in \
		run) ./run.sh ;; \
		check) ./run.sh check ;; \
		stacked|tree|uaf) ./test-boot.sh "$$ARCEOS_MODE" ;; \
		*) echo "ARCEOS_MODE must be run, check, stacked, tree or uaf" >&2; exit 2 ;; \
	esac

# Run one initramfs case through the StarryOS kernel and the KMiri user ABI.
.PHONY: starryos
starryos:
	@cd "$(PROJ)/tgoskits/os/StarryOS/kmiri" && ./run.sh "$${TEST:-pid1-fault}"

MIRI_TEST_NAME := debugger_test
MIRI_TEST_FILE := tests/pass/$(MIRI_TEST_NAME).rs
__KMIRI_DIR_TARGET := $(PROJ)/kmiri/target
ANALYSIS_DIR := $(__KMIRI_DIR_TARGET)/analysis
.PHONY: debugger
debugger: install
	export __KMIRI_DIR_TARGET=$(__KMIRI_DIR_TARGET) && \
	export LD_LIBRARY_PATH=$(SYSROOT)/lib && \
    trap 'rm -f $(MIRI_TEST_NAME)' EXIT && \
	rm -rf $(ANALYSIS_DIR) && \
	kmiri-helper $(MIRI_TEST_FILE) --emit=metadata && \
	mv $(ANALYSIS_DIR)/*.json $(__KMIRI_DIR_TARGET)/analysis.json && \
	MIRIFLAGS="$(MIRIFLAGS) --debugger" ./miri run $(MIRI_TEST_FILE)

# This filter can be a substring in the path, e.g. a prefix `no-paging`
# to run all pass and fail tests. The default filter is for all kmiri tests.
MIRI_TEST_FILTER ?= kmiri
BLESS ?=
.PHONY: test
test: install
	./miri test $(if $(BLESS),--bless) $(MIRI_TEST_FILTER)

.PHONY: kmiri-setup
# This generate a precompiled sysroot in `/root/.cache/miri`.
kmiri-setup: install
	export LD_LIBRARY_PATH=$(SYSROOT)/lib/rustlib/x86_64-unknown-linux-gnu/lib && \
	which cargo-miri && \
    cargo miri setup

.PHONY: test-in-blueos
test-in-blueos: kmiri-setup
	export __KMIRI_DIR_TARGET=$(__KMIRI_DIR_TARGET) && \
	export MIRI_SYSROOT="$(MIRI_SYSROOT_REBUILT)" && \
	export LD_LIBRARY_PATH=$(SYSROOT)/lib/rustlib/x86_64-unknown-linux-gnu/lib && \
    trap 'rm -f $(MIRI_TEST_NAME)' EXIT && \
	rm -rf $(ANALYSIS_DIR) && \
	kmiri-helper $(MIRI_TEST) && \
	mv $(ANALYSIS_DIR)/*.json $(__KMIRI_DIR_TARGET)/analysis.json && \
	MIRIFLAGS=--debugger ./miri run $(MIRI_TEST)
