//@compile-flags: -Zkmiri-toml=dev/test_utils/clock.toml
//! `[clock] nanos_per_basic_block` in the KMiri config is how much time a basic
//! block takes.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

fn main() {
    let start = irq::now();
    for _ in 0..1000 {
        std::hint::black_box(());
    }
    let elapsed = irq::now() - start;
    assert!(elapsed >= 100_000 && elapsed % 100 == 0, "{elapsed}");
}
