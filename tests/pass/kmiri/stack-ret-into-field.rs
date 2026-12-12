//! A call whose return value goes into a field of a local of the caller that
//! is not in memory yet: `<((A, u64), (A, u64)) as Clone>::clone` is built by
//! the compiler as `_0.0 = clone(&self.0); _0.1 = clone(&self.1)`.
//!
//! The local `_0` (48 bytes) gets its stack address when the first call
//! returns, while the locals of the returning frame are still live. Only the
//! 24 bytes of the return value are reserved above them, so `_0` must not be
//! put there: it used to get the address of a live local of the returning
//! frame, and the interpreter panicked when the second one was freed.

#[derive(Clone, Copy, Default)]
struct A {
    a: u64,
    b: u64,
}

#[derive(Clone, Default)]
struct File {
    loc: ((A, u64), (A, u64)),
}

fn main() {
    let f = File { loc: ((A { a: 1, b: 2 }, 3), (A { a: 4, b: 5 }, 6)) };
    let g = std::hint::black_box(&f).clone();
    assert_eq!(g.loc.0.0.a, 1);
    assert_eq!(g.loc.0.0.b, 2);
    assert_eq!(g.loc.0.1, 3);
    assert_eq!(g.loc.1.0.a, 4);
    assert_eq!(g.loc.1.0.b, 5);
    assert_eq!(g.loc.1.1, 6);
}
