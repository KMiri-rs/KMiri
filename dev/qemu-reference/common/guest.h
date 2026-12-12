/* What the bare-metal reference guests share: a multiboot entry, port and
 * memory access, output on QEMU's debug console (port 0xe9), an interrupt
 * handler that counts, and the end of the run (isa-debug-exit at 0xf4).
 *
 * A guest prints one observation a line, `name=<hex>` (no `0x`: Miri's test
 * harness rewrites long `0x` numbers in a test's output). The KMiri test of
 * the same device makes the same accesses and prints the same lines; its
 * expected output is the file this guest wrote on QEMU. */

__asm__(".section .multiboot\n"
        ".align 4\n"
        ".long 0x1BADB002\n"
        ".long 0\n"
        ".long -(0x1BADB002)\n"
        ".text\n"
        ".globl _start\n"
        "_start:\n"
        "    mov $stack_top, %esp\n"
        "    call main\n"
        "1:  hlt\n"
        "    jmp 1b\n"
        ".globl irq_stub\n"
        "irq_stub:\n"
        "    pusha\n"
        "    cld\n"
        "    call irq_handler\n"
        "    popa\n"
        "    iret\n"
        ".globl ignore_stub\n"
        "ignore_stub:\n"
        "    iret\n"
        ".bss\n"
        ".align 16\n"
        "    .skip 16384\n"
        "stack_top:\n"
        ".text\n");

extern void irq_stub(void);
extern void ignore_stub(void);

static inline void outb(unsigned short port, unsigned char val) {
    __asm__ volatile("outb %0, %1" : : "a"(val), "Nd"(port));
}

static inline unsigned char inb(unsigned short port) {
    unsigned char val;
    __asm__ volatile("inb %1, %0" : "=a"(val) : "Nd"(port));
    return val;
}

static inline void outl(unsigned short port, unsigned val) {
    __asm__ volatile("outl %0, %1" : : "a"(val), "Nd"(port));
}

static inline unsigned inl(unsigned short port) {
    unsigned val;
    __asm__ volatile("inl %1, %0" : "=a"(val) : "Nd"(port));
    return val;
}

static inline unsigned rd32(unsigned addr) { return *(volatile unsigned *)addr; }
static inline void wr32(unsigned addr, unsigned val) { *(volatile unsigned *)addr = val; }
static inline unsigned rd16(unsigned addr) { return *(volatile unsigned short *)addr; }
static inline void wr16(unsigned addr, unsigned val) { *(volatile unsigned short *)addr = val; }
static inline unsigned rd8(unsigned addr) { return *(volatile unsigned char *)addr; }
static inline void wr8(unsigned addr, unsigned val) { *(volatile unsigned char *)addr = val; }

static void put(char c) { outb(0xe9, c); }

static void puts_(const char *s) {
    while (*s)
        put(*s++);
}

/* `name=<value in hex>`, as Rust's `{:x}` writes it. */
static void line(const char *name, unsigned value) {
    puts_(name);
    put('=');
    int started = 0;
    for (int shift = 28; shift >= 0; shift -= 4) {
        unsigned digit = (value >> shift) & 0xf;
        if (digit || started || shift == 0) {
            put(digit < 10 ? '0' + digit : 'a' + digit - 10);
            started = 1;
        }
    }
    put('\n');
}

#define LAPIC 0xfee00000u
#define IOAPIC 0xfec00000u
#define VECTOR 0x30

static volatile unsigned ticks;

void irq_handler(void) {
    ticks++;
    wr32(LAPIC + 0xb0, 0); /* EOI */
}

struct gate {
    unsigned short offset_low, selector;
    unsigned char zero, type;
    unsigned short offset_high;
} __attribute__((packed));

static struct gate idt[256];

/* Interrupt vector VECTOR counts in `ticks`; the 8259 PICs are masked and the
 * local APIC is on. */
static void interrupts_init(void) {
    unsigned short cs;
    __asm__ volatile("mov %%cs, %0" : "=r"(cs));
    for (int i = 0; i < 256; i++) {
        unsigned handler = (unsigned)(i == VECTOR ? irq_stub : ignore_stub);
        idt[i].offset_low = handler & 0xffff;
        idt[i].selector = cs;
        idt[i].zero = 0;
        idt[i].type = 0x8e;
        idt[i].offset_high = handler >> 16;
    }
    struct {
        unsigned short limit;
        unsigned base;
    } __attribute__((packed)) idtr = {sizeof idt - 1, (unsigned)idt};
    __asm__ volatile("lidt %0" : : "m"(idtr));
    outb(0x21, 0xff);
    outb(0xa1, 0xff);
    wr32(LAPIC + 0x80, 0);
    wr32(LAPIC + 0xf0, 0x1ff);
}

static unsigned ioapic_read(unsigned reg) {
    wr32(IOAPIC, reg);
    return rd32(IOAPIC + 0x10);
}

static void ioapic_write(unsigned reg, unsigned val) {
    wr32(IOAPIC, reg);
    wr32(IOAPIC + 0x10, val);
}

/* I/O APIC pin `pin`: edge-triggered, unmasked, VECTOR, to APIC 0. */
static void ioapic_route(unsigned pin) {
    ioapic_write(0x11 + 2 * pin, 0);
    ioapic_write(0x10 + 2 * pin, VECTOR);
}

static void sti(void) { __asm__ volatile("sti"); }
static void cli(void) { __asm__ volatile("cli"); }

/* Channel 2 of the PIT counts the time: start it, then ask how many ticks of
 * 1/1193182 s have gone by (up to 65535). */
static void stopwatch_start(void) {
    outb(0x61, (inb(0x61) & ~2) | 1);
    outb(0x43, 0xb0);
    outb(0x42, 0);
    outb(0x42, 0);
}

static unsigned stopwatch(void) {
    outb(0x43, 0x80);
    unsigned low = inb(0x42);
    unsigned high = inb(0x42);
    return (0 - (low | high << 8)) & 0xffff;
}

static void finish(void) {
    puts_("done\n");
    outb(0xf4, 0);
}
