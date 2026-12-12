/* The HPET while it runs: the rate of its counter, and how many interrupts
 * timer 0 sends in a stretch of time (measured with channel 2 of the PIT) in
 * periodic and one-shot mode, with a comparator that is already behind the
 * counter, without its interrupt enabled, and with legacy replacement
 * routing. The counter counts 10 ns. */
#include "guest.h"

#define HPET 0xfed00000u
#define CONFIG 0x010
#define COUNTER 0x0f0
#define T0_CONFIG 0x100
#define T0_COMPARATOR 0x108
#define ENABLE 1u
#define LEGACY 2u
#define TN_ENABLE (1u << 2)
#define TN_PERIODIC (1u << 3)
#define TN_SETVAL (1u << 6)

static void wr(unsigned reg, unsigned val) { wr32(HPET + reg, val); }
static unsigned rd(unsigned reg) { return rd32(HPET + reg); }

/* The interrupts in `span` ticks of the PIT after timer 0 is set up: routed
 * to I/O APIC pin `route`, with a comparator `delta` counts from now (two's
 * complement: behind the counter if negative) and, if `period` is not 0,
 * periodic with that period; its interrupt enabled or not. */
static unsigned count(unsigned general, unsigned route, int delta, unsigned period, unsigned enable,
                      unsigned span) {
    cli();
    wr(T0_CONFIG, 0);
    wr(CONFIG, general);
    unsigned config = route << 9;
    /* As a one-shot timer, both halves of the comparator can be written. */
    wr(T0_CONFIG, config);
    wr(T0_COMPARATOR + 4, 0);
    wr(T0_COMPARATOR, rd(COUNTER) + delta);
    if (period) {
        /* With "value set", the next write is the comparator again; the one
         * after it is the period. */
        wr(T0_CONFIG, config | TN_PERIODIC | TN_SETVAL);
        wr(T0_COMPARATOR, rd(COUNTER) + delta);
        wr(T0_COMPARATOR, period);
        config |= TN_PERIODIC;
    }
    ticks = 0;
    stopwatch_start();
    wr(T0_CONFIG, config | enable);
    sti();
    while (stopwatch() < span)
        ;
    cli();
    wr(T0_CONFIG, 0);
    return ticks;
}

void main(void) {
    interrupts_init();
    ioapic_route(20);

    /* The counter starts at 0 and counts 100 000 a millisecond: about a
     * million in 10 ms (11932 ticks of the PIT), printed in units of 10 000. */
    wr(COUNTER, 0);
    wr(COUNTER + 4, 0);
    wr(CONFIG, ENABLE);
    stopwatch_start();
    unsigned before = rd(COUNTER);
    while (stopwatch() < 11932)
        ;
    line("counter.in-10ms", (rd(COUNTER) - before + 5000) / 10000);

    /* Periodic, every millisecond from one millisecond on; 10.5 ms. */
    line("periodic.1ms.in-10.5ms", count(ENABLE, 20, 100000, 100000, TN_ENABLE, 12529));
    /* Once, after 2 ms; 5 ms. */
    line("one-shot.2ms.in-5ms", count(ENABLE, 20, 200000, 0, TN_ENABLE, 5966));
    /* The comparator is behind the counter: the timer fires at once. */
    line("one-shot.behind.in-1ms", count(ENABLE, 20, -1000, 0, TN_ENABLE, 1193));
    /* Its interrupt is not enabled: nothing. */
    line("one-shot.not-enabled.in-5ms", count(ENABLE, 20, 200000, 0, 0, 5966));
    /* Legacy replacement routing: timer 0 has pin 2, whatever its route. */
    ioapic_write(0x10 + 2 * 20, 0x10000);
    ioapic_route(2);
    line("legacy.periodic.1ms.in-5.5ms", count(ENABLE | LEGACY, 20, 100000, 100000, TN_ENABLE, 6563));
    wr(CONFIG, 0);
    finish();
}
