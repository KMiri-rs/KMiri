# Builds the bare-metal reference guest NAME (NAME/NAME_guest.c) and runs it on
# QEMU (q35, TCG, user-space interrupt controllers; or, if NAME/machine says
# so, the RISC-V `virt` machine). What the guest printed goes to
# NAME/result-qemu-<version>.txt.
# NAME/qemu-args, if there, has more arguments for QEMU (the device under test).
# Usage: run.sh NAME [extra QEMU arguments]
here=$(cd "$(dirname "$0")/.." && pwd)
name=$1; shift
build=${TMPDIR:-/tmp}/kmiri-qemu-reference-$name
mkdir -p $build
if [ "$(cat $here/$name/machine 2>/dev/null)" = riscv64-virt ]; then
    # QEMU's RISC-V `virt` machine: the guest runs in machine mode from the
    # start of RAM, prints on the UART and ends through the test device.
    cat > $build/link.ld <<'LD'
ENTRY(_start)
SECTIONS {
  . = 0x80000000;
  .text : { *(.text.entry) *(.text*) }
  .rodata : { *(.rodata*) }
  .data : { *(.data*) *(.sdata*) }
  .bss : { *(.bss*) *(.sbss*) *(COMMON) }
  . = ALIGN(16);
  . += 0x4000;
  stack_top = .;
}
LD
    clang --target=riscv64-unknown-elf -march=rv64imac -mabi=lp64 -mcmodel=medany -mno-relax -ffreestanding \
        -fno-builtin -fno-pic -nostdlib -O1 -I$here/common -c -o $build/guest.o $here/$name/${name}_guest.c 2> $build/cc.log \
        && ld.lld -T $build/link.ld -o $build/guest.elf $build/guest.o 2>> $build/cc.log || { cat $build/cc.log; exit 1; }
    version=$(qemu-system-riscv64 --version | sed -n 's/^QEMU emulator version \([0-9.]*\).*/\1/p')
    out=$here/$name/result-qemu-$version.txt
    timeout 60 qemu-system-riscv64 -machine virt -bios none -m 64 -display none -monitor none \
        -serial file:$out -kernel $build/guest.elf $(cat $here/$name/qemu-args 2>/dev/null) "$@"
    echo "QEMU $version, exit $?: $out"
    cat $out
    exit
fi
cat > $build/link.ld <<'LD'
ENTRY(_start)
SECTIONS {
  . = 1M;
  .text : { *(.multiboot) *(.text*) }
  .rodata : { *(.rodata*) }
  .data : { *(.data*) }
  .bss : { *(.bss*) *(COMMON) }
}
LD
gcc -m32 -ffreestanding -fno-pic -fno-pie -no-pie -fno-stack-protector -mgeneral-regs-only -nostdlib -static -O1 \
    -I$here/common -Wl,-T,$build/link.ld -Wl,--build-id=none -o $build/guest.elf $here/$name/${name}_guest.c 2> $build/cc.log || { cat $build/cc.log; exit 1; }
version=$(qemu-system-x86_64 --version | sed -n 's/^QEMU emulator version \([0-9.]*\).*/\1/p')
out=$here/$name/result-qemu-$version.txt
timeout 60 qemu-system-x86_64 -machine q35 -accel tcg -m 64 -display none -nic none -serial null \
    -debugcon file:$out -device isa-debug-exit,iobase=0xf4,iosize=0x04 -kernel $build/guest.elf \
    $(cat $here/$name/qemu-args 2>/dev/null) "$@"
echo "QEMU $version, exit $?: $out"
cat $out
