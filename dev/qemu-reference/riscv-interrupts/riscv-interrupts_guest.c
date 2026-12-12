/* The interrupts of QEMU's RISC-V `virt` machine as hart 0 takes them in
 * machine mode: the CLINT's timer (as the machine starts, set ahead, set in
 * the past, masked) and software interrupt, the PLIC's external interrupt
 * for the UART (source 10), also after the UART let its line fall again,
 * and the order of the three when all are pending. */
#include "guest-riscv.h"

#define CLINT 0x2000000ul
#define MSIP CLINT
#define MTIMECMP (CLINT + 0x4000)
#define MTIME (CLINT + 0xbff8)
#define PLIC 0xc000000ul
#define PLIC_PRIORITY_10 (PLIC + 4 * 10)
#define PLIC_ENABLE (PLIC + 0x2000)
#define PLIC_CLAIM (PLIC + 0x200004)
#define UART_IER 0x10000001ul

#define SOFTWARE 3
#define TIMER 7
#define EXTERNAL 11

__asm__(".align 4\n"
        ".globl trap_entry\n"
        "trap_entry:\n"
        "    addi sp, sp, -128\n"
        "    sd ra, 0(sp)\n"
        "    sd t0, 8(sp)\n"
        "    sd t1, 16(sp)\n"
        "    sd t2, 24(sp)\n"
        "    sd t3, 32(sp)\n"
        "    sd t4, 40(sp)\n"
        "    sd t5, 48(sp)\n"
        "    sd t6, 56(sp)\n"
        "    sd a0, 64(sp)\n"
        "    sd a1, 72(sp)\n"
        "    sd a2, 80(sp)\n"
        "    sd a3, 88(sp)\n"
        "    sd a4, 96(sp)\n"
        "    sd a5, 104(sp)\n"
        "    sd a6, 112(sp)\n"
        "    sd a7, 120(sp)\n"
        "    call trap\n"
        "    ld ra, 0(sp)\n"
        "    ld t0, 8(sp)\n"
        "    ld t1, 16(sp)\n"
        "    ld t2, 24(sp)\n"
        "    ld t3, 32(sp)\n"
        "    ld t4, 40(sp)\n"
        "    ld t5, 48(sp)\n"
        "    ld t6, 56(sp)\n"
        "    ld a0, 64(sp)\n"
        "    ld a1, 72(sp)\n"
        "    ld a2, 80(sp)\n"
        "    ld a3, 88(sp)\n"
        "    ld a4, 96(sp)\n"
        "    ld a5, 104(sp)\n"
        "    ld a6, 112(sp)\n"
        "    ld a7, 120(sp)\n"
        "    addi sp, sp, 128\n"
        "    mret\n");

extern void trap_entry(void);

/* How many interrupts of each kind were taken, the source the last claim
 * returned, and the `mcause` codes in the order taken, a hex digit each. */
static volatile unsigned timer, software, external, claimed, order;

static void set_mtimecmp(unsigned long value) { *(volatile unsigned long *)MTIMECMP = value; }
static unsigned long mtime(void) { return *(volatile unsigned long *)MTIME; }

/* Each handler takes away what raised its interrupt. */
void trap(void) {
    unsigned long cause;
    __asm__ volatile("csrr %0, mcause" : "=r"(cause));
    unsigned code = cause & 0xff;
    order = order * 16 + code;
    if (code == TIMER) {
        timer++;
        set_mtimecmp(~0ul);
    } else if (code == SOFTWARE) {
        software++;
        wr32(MSIP, 0);
    } else if (code == EXTERNAL) {
        external++;
        claimed = rd32(PLIC_CLAIM);
        wr8(UART_IER, 0);
        wr32(PLIC_CLAIM, claimed);
    } else {
        line("unexpected", code);
        finish();
    }
}

static void on(void) { __asm__ volatile("csrs mstatus, %0" : : "r"(8ul)); }
static void off(void) { __asm__ volatile("csrc mstatus, %0" : : "r"(8ul)); }
static void set_mie(unsigned long bits) { __asm__ volatile("csrw mie, %0" : : "r"(bits)); }

/* Interrupts on for `ticks` of the timer (100 ns each), then off. */
static void run(unsigned long ticks) {
    unsigned long start = mtime();
    on();
    while (mtime() - start < ticks)
        ;
    off();
}

static void reset_counts(void) { timer = software = external = claimed = order = 0; }

void main(void) {
    __asm__ volatile("csrw mtvec, %0" : : "r"((unsigned long)trap_entry));
    unsigned long all = 1ul << TIMER | 1ul << SOFTWARE | 1ul << EXTERNAL;
    set_mie(all);

    /* As the machine starts, before anything has written the compare register. */
    run(1000);
    line("timer.at-start", timer);

    /* The compare register 1 ms ahead (10 000 ticks): after 0.5 ms, after 2 ms. */
    reset_counts();
    set_mtimecmp(mtime() + 10000);
    run(5000);
    line("timer.1ms.after-0.5ms", timer);
    run(15000);
    line("timer.1ms.after-2ms", timer);

    /* The compare register behind the time. */
    reset_counts();
    set_mtimecmp(mtime() - 1);
    run(1000);
    line("timer.behind", timer);

    /* Masked (its bit of `mie` clear), then unmasked. */
    reset_counts();
    set_mie(all & ~(1ul << TIMER));
    set_mtimecmp(0);
    run(1000);
    line("timer.masked", timer);
    set_mie(all);
    run(1000);
    line("timer.unmasked", timer);

    /* The software interrupt. */
    reset_counts();
    wr32(MSIP, 1);
    run(1000);
    line("software", software);

    /* The external interrupt: the UART raises its line ("transmit holding
     * register empty", enabled); source 10 has a priority and is enabled. */
    reset_counts();
    wr32(PLIC_PRIORITY_10, 1);
    wr32(PLIC_ENABLE, 1 << 10);
    wr8(UART_IER, 2);
    run(1000);
    line("external", external);
    line("external.claimed", claimed);

    /* The UART raises its line and lets it fall again before interrupts are on. */
    reset_counts();
    wr8(UART_IER, 2);
    wr8(UART_IER, 0);
    run(1000);
    line("external.raised-and-dropped", external);
    line("external.raised-and-dropped.claimed", claimed);

    /* All three at once: the order in which they are taken. */
    reset_counts();
    set_mtimecmp(0);
    wr32(MSIP, 1);
    wr8(UART_IER, 2);
    run(1000);
    line("order", order);

    wr32(PLIC_ENABLE, 0);
    wr32(PLIC_PRIORITY_10, 0);
    finish();
}
