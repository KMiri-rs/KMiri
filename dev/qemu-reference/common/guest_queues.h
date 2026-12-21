/* What the guests of gen_queues.py use besides guest.h: the memory that holds
 * the rings and the buffers. Its places are given as offsets. */
#include "guest.h"

static unsigned char mem[0x10000] __attribute__((aligned(0x1000)));

static inline unsigned long at(unsigned long off) { return (unsigned long)mem + off; }

static inline unsigned mr32(unsigned long off) { return rd32(at(off)); }
static inline unsigned mr16(unsigned long off) { return rd16(at(off)); }
static inline unsigned mr8(unsigned long off) { return rd8(at(off)); }
static inline void m32(unsigned long off, unsigned val) { wr32(at(off), val); }
static inline void m16(unsigned long off, unsigned val) { wr16(at(off), val); }
static inline void m8(unsigned long off, unsigned val) { wr8(at(off), val); }
static inline void m64(unsigned long off, unsigned long val) {
    *(volatile unsigned long *)at(off) = val;
}

/* The device sees what was written to memory before a register is written. */
static inline void fence(void) { __asm__ volatile("fence iorw, iorw" ::: "memory"); }

/* The address of a place, to memory and to a pair of registers. */
static inline void maddr(unsigned long off, unsigned long target) { m64(off, at(target)); }
static inline void wraddr(unsigned long reg, unsigned long target) {
    wr32(reg, (unsigned)at(target));
    wr32(reg + 4, (unsigned)(at(target) >> 32));
}

static void zero(unsigned long off, unsigned len) {
    for (unsigned i = 0; i < len; i++)
        m8(off + i, 0);
}

static void fill(unsigned long off, unsigned len, unsigned seed) {
    for (unsigned i = 0; i < len; i++)
        m8(off + i, seed * 31 + i + (i >> 8));
}

static void text(unsigned long off, const char *s) {
    while (*s)
        m8(off++, *s++);
}

/* FNV-1a. */
static unsigned hash(unsigned long off, unsigned len) {
    unsigned h = 0x811c9dc5u;
    for (unsigned i = 0; i < len; i++)
        h = (h ^ mr8(off + i)) * 0x01000193u;
    return h;
}

/* Until the 2 bytes at `off` are `value`. If they do not become that, the
 * guest says so and goes on. */
static void wait(unsigned long off, unsigned value) {
    for (unsigned i = 0; i < 200000000u; i++) {
        if (mr16(off) == value) {
            fence();
            return;
        }
    }
    line("timeout", mr16(off));
}

static void settle(void) {
    for (volatile unsigned i = 0; i < 20000000u; i++)
        ;
}
