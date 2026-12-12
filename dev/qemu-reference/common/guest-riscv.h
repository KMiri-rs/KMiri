/* What the bare-metal reference guests for QEMU's RISC-V `virt` machine
 * share: an entry in machine mode, memory access, output, and the end of the
 * run (the test device at 0x100000).
 *
 * As in `guest.h`, a guest prints one observation a line, `name=<hex>`. The
 * lines are kept in memory and written to the UART at the end, so that the
 * output does not touch the UART while a guest looks at its interrupt. */

__asm__(".section .text.entry\n"
        ".globl _start\n"
        "_start:\n"
        "    la sp, stack_top\n"
        "    call main\n"
        "1:  j 1b\n"
        ".text\n");

static inline unsigned rd32(unsigned long addr) { return *(volatile unsigned *)addr; }
static inline void wr32(unsigned long addr, unsigned val) { *(volatile unsigned *)addr = val; }
static inline unsigned rd16(unsigned long addr) { return *(volatile unsigned short *)addr; }
static inline void wr16(unsigned long addr, unsigned val) { *(volatile unsigned short *)addr = val; }
static inline unsigned rd8(unsigned long addr) { return *(volatile unsigned char *)addr; }
static inline void wr8(unsigned long addr, unsigned val) { *(volatile unsigned char *)addr = val; }

/* A plain load of a byte of memory; what it reads is not used. */
static inline void touch(unsigned long addr) { (void)*(volatile unsigned char *)addr; }

static char output[16384];
static unsigned output_len;

static void put(char c) {
    if (output_len < sizeof output)
        output[output_len++] = c;
}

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

static void finish(void) {
    puts_("done\n");
    for (unsigned i = 0; i < output_len; i++)
        wr8(0x10000000ul, output[i]);
    wr32(0x100000ul, 0x5555);
    for (;;)
        ;
}
