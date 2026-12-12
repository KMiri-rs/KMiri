# Builds the bare-metal guest and runs it on QEMU (TCG, q35, user-space
# interrupt controllers). Usage: run.sh OUTDIR
here=$(cd "$(dirname "$0")" && pwd)
out=$1; mkdir -p $out
cat > $out/link.ld <<'LD'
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
    -Wl,-T,$out/link.ld -Wl,--build-id=none -o $out/pit_guest.elf $here/pit_guest.c || exit 1
grub-file --is-x86-multiboot $out/pit_guest.elf && echo "multiboot ok"
qemu-system-x86_64 --version | head -n 1
for accel in "tcg" ; do
  echo "== -machine q35 -accel $accel"
  timeout 60 qemu-system-x86_64 -machine q35 -accel $accel -m 64 -display none -nic none \
      -debugcon file:$out/debug-$accel.txt -device isa-debug-exit,iobase=0xf4,iosize=0x04 \
      -kernel $out/pit_guest.elf
  echo "qemu exit $?"
  cat $out/debug-$accel.txt
done
