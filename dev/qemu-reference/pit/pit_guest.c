/* A bare-metal guest that counts the interrupts QEMU's PIT (channel 0) gives
 * through the I/O APIC (pin 2, edge-triggered) in a fixed stretch of time,
 * measured with channel 2 of the same PIT. Results go to the debug console
 * (port 0xe9); a write to port 0xf4 ends QEMU (isa-debug-exit). */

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

#define LAPIC ((volatile unsigned *)0xfee00000)
#define IOAPIC_SEL (*(volatile unsigned *)0xfec00000)
#define IOAPIC_WIN (*(volatile unsigned *)0xfec00010)
#define VECTOR 0x30

static volatile unsigned ticks;

void irq_handler(void) {
    ticks++;
    LAPIC[0xb0 / 4] = 0; /* EOI */
}

struct gate {
    unsigned short offset_low, selector;
    unsigned char zero, type;
    unsigned short offset_high;
} __attribute__((packed));

static struct gate idt[256];

static void put(char c) { outb(0xe9, c); }

static void puts_(const char *s) {
    while (*s)
        put(*s++);
}

static void putn(unsigned n) {
    char buf[12];
    int i = 0;
    do {
        buf[i++] = '0' + n % 10;
        n /= 10;
    } while (n);
    while (i)
        put(buf[--i]);
}

/* Ticks of the PIT's clock since channel 2 was loaded with 65536 in mode 0. */
static unsigned elapsed(void) {
    outb(0x43, 0x80); /* latch channel 2 */
    unsigned low = inb(0x42);
    unsigned high = inb(0x42);
    return (0 - (low | high << 8)) & 0xffff;
}

/* Interrupts from channel 0 in `mode` with `count`, over `span` ticks. */
static void measure(unsigned mode, unsigned count, unsigned span) {
    __asm__ volatile("cli");
    /* Quiet channel 0 (mode 0 with a count that expires at once), and take
     * what the previous setting left pending, so that it is not counted. */
    outb(0x43, 0x30);
    outb(0x40, 2);
    outb(0x40, 0);
    outb(0x61, (inb(0x61) & ~2) | 1);
    outb(0x43, 0xb0);
    outb(0x42, 0);
    outb(0x42, 0);
    __asm__ volatile("sti");
    while (elapsed() < 200)
        ;
    __asm__ volatile("cli");
    outb(0x43, 0x30 | mode << 1);
    outb(0x40, count & 0xff);
    outb(0x40, count >> 8);
    outb(0x61, (inb(0x61) & ~2) | 1); /* gate of channel 2 high, speaker off */
    outb(0x43, 0xb0);                 /* channel 2: low then high, mode 0 */
    outb(0x42, 0);
    outb(0x42, 0);
    ticks = 0;
    __asm__ volatile("sti");
    while (elapsed() < span)
        ;
    __asm__ volatile("cli");
    unsigned n = ticks;
    puts_("mode ");
    putn(mode);
    puts_(" count ");
    putn(count);
    puts_(": ");
    putn(n);
    puts_(" interrupts in ");
    putn(span);
    puts_(" ticks (");
    putn(span / count);
    puts_(" periods)\n");
}

void main(void) {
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

    outb(0x21, 0xff); /* mask the 8259 PICs */
    outb(0xa1, 0xff);
    LAPIC[0x80 / 4] = 0;     /* task priority 0 */
    LAPIC[0xf0 / 4] = 0x1ff; /* enable the local APIC */
    IOAPIC_SEL = 0x15;       /* pin 2: destination APIC 0 */
    IOAPIC_WIN = 0;
    IOAPIC_SEL = 0x14; /* pin 2: vector, fixed, edge, unmasked */
    IOAPIC_WIN = VECTOR;

    puts_("PIT channel 0 through I/O APIC pin 2\n");
    measure(3, 2000, 50000);
    measure(3, 2001, 50000);
    measure(2, 2000, 50000);
    measure(2, 1193, 50000);
    measure(0, 1000, 50000);
    measure(0, 1000, 50000);
    measure(4, 1000, 50000);
    measure(1, 1000, 50000);
    measure(5, 1000, 50000);
    measure(3, 2000, 3500);
    measure(3, 2000, 49500);
    measure(3, 2000, 50500);
    measure(2, 2000, 49500);
    measure(2, 2000, 50500);
    measure(2, 1193, 3500);
    measure(3, 2000, 500);
    measure(3, 2000, 1500);
    measure(3, 2000, 2500);
    puts_("done\n");
    outb(0xf4, 0);
}
