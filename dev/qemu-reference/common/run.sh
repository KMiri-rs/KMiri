# Builds the bare-metal reference guest NAME (NAME/NAME_guest.c) and runs it on
# QEMU's RISC-V `virt` machine: in machine mode from the start of RAM. The
# guest prints on the UART and ends through the test device; what it printed
# goes to NAME/result-qemu-<version>.txt.
# NAME/qemu-args has the arguments that give QEMU the device under test.
# Usage: run.sh NAME [extra QEMU arguments]
here=$(cd "$(dirname "$0")/.." && pwd)
name=$1; shift
build=${TMPDIR:-/tmp}/kmiri-qemu-reference-$name
mkdir -p $build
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
    -serial file:$out -kernel $build/guest.elf $(cat $here/$name/qemu-args) "$@"
echo "QEMU $version, exit $?: $out"
cat $out
