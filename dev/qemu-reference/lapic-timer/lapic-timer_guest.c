/* The local APIC timer: how many interrupts it sends in a stretch of time
 * (measured with channel 2 of the PIT), in periodic and one-shot mode, with
 * several divide configurations, masked, and stopped. One count of the timer
 * is a nanosecond times the divisor (QEMU's APIC bus runs at 1 GHz). */
#include "guest.h"

/* The interrupts in `span` ticks of the PIT (838 ns each) after the timer is
 * started with `lvt`, the divide configuration `divide` and `initial`. */
static unsigned count(unsigned lvt, unsigned divide, unsigned initial, unsigned span) {
    cli();
    wr32(LAPIC + 0x380, 0);
    wr32(LAPIC + 0x3e0, divide);
    wr32(LAPIC + 0x320, lvt);
    ticks = 0;
    stopwatch_start();
    wr32(LAPIC + 0x380, initial);
    sti();
    while (stopwatch() < span)
        ;
    cli();
    return ticks;
}

#define PERIODIC (1u << 17)
#define MASKED (1u << 16)

void main(void) {
    interrupts_init();
    /* A period of 1 000 001 ns; 10.5 ms. */
    line("periodic.1ms.in-10.5ms", count(VECTOR | PERIODIC, 0xb, 1000000, 12529));
    /* Divided by 16: a period of 1 600 016 ns; 20 ms. */
    line("periodic.div16.in-20ms", count(VECTOR | PERIODIC, 0x3, 100000, 23864));
    /* Divided by 128: a period of 1 280 128 ns; 10.5 ms. */
    line("periodic.div128.in-10.5ms", count(VECTOR | PERIODIC, 0xa, 10000, 12529));
    /* Once, after 2 ms; 5 ms. Then the count stays at 0. */
    line("one-shot.2ms.in-5ms", count(VECTOR, 0xb, 2000000, 5966));
    line("one-shot.current-after", rd32(LAPIC + 0x390));
    /* A masked entry sends nothing; the timer still runs and reloads. */
    line("masked.periodic.in-5ms", count(VECTOR | PERIODIC | MASKED, 0xb, 1000000, 5966));
    /* Writing 0 to the initial count stops the timer. */
    count(VECTOR | PERIODIC, 0xb, 1000000, 2983);
    wr32(LAPIC + 0x380, 0);
    ticks = 0;
    stopwatch_start();
    sti();
    while (stopwatch() < 5966)
        ;
    cli();
    line("stopped.in-5ms", ticks);
    line("stopped.current", rd32(LAPIC + 0x390));
    finish();
}
