// A panic that unwinds without looking for a handler first (`std`'s, under
// Miri) must not go on into the interrupted code, where `catch_unwind` would
// take it: no processor unwinds through the stub that calls the entry.
//@error-in-other-file: a panic unwound out of the interrupt entry of the kernel
//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

fn entry(_kind: u32, _line: u32) {
    panic!("in a handler");
}

fn main() {
    irq::register_entry(entry);
    irq::enable();
    let _ = std::panic::catch_unwind(irq::raise);
}
