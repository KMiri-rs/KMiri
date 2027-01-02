#[allow(unsafe_op_in_unsafe_fn)]
#[path = "../../../../../dev/test_utils/physical_copy.rs"]
mod memory;
#[path = "../../../../../dev/test_utils/user_step.rs"]
mod user_step;

use memory::*;
use user_step::{UserPosition, next_syscall};

unsafe extern "Rust" {
    fn kern_miri_u_exec_bind(ctx: usize, id: *const u8, len: usize, bias: usize);
    fn kern_miri_user_end(ctx: usize);
}

type Image = ([u8; 20], usize);
const BASE: usize = 0x4000_0000;

fn root(ctx: usize) -> usize {
    PT + ctx * 0x4000
}

fn prepare(ctx: usize) {
    let pt = root(ctx);
    let frame = SRC + 0x200000 * ctx;
    unsafe {
        kern_miri_alloc_pages(pt, 4);
        kern_miri_pool_born(at(KERNEL + pt), 4 * 4096, 4096);
        kern_miri_alloc_pages(frame, 16);
        at(KERNEL + pt + 256 * 8).cast::<usize>().write(0x81);
        at(KERNEL + pt + 511 * 8).cast::<usize>().write((pt + 3 * 4096) | 3);
        at(KERNEL + pt + 3 * 4096 + 510 * 8).cast::<usize>().write(0x83);
        at(KERNEL + pt).cast::<usize>().write((pt + 4096) | 7);
        at(KERNEL + pt + 4096 + 8).cast::<usize>().write((pt + 8192) | 7);
        at(KERNEL + pt + 8192).cast::<usize>().write(frame | 0x87);
    }
}

fn launch(ctx: usize, (id, pc): Image, bias: usize) -> UserPosition {
    unsafe {
        kern_miri_set_root_page_table(root(ctx));
        kern_miri_u_exec_bind(ctx, id.as_ptr(), id.len(), bias);
    }
    UserPosition { pc: pc + bias, sp: BASE + 0xe000 + 16 * ctx, tls: BASE + 0xf000, values: [0; 4] }
}

fn begin_bound(ctx: usize, mut pos: UserPosition, bias: usize, n: usize) -> UserPosition {
    let (nr, [initial, current, tls, zero, addr, tls_addr]) = next_syscall(ctx, &mut pos);
    assert_eq!([nr, initial, current, tls, zero], [10, n, n + ctx, 7 + ctx, ctx]);
    assert_eq!(tls_addr, pos.tls);
    assert!((BASE + bias..BASE + bias + 0x4000).contains(&addr));
    assert_eq!(unsafe { at(addr).cast::<usize>().read() }, n + ctx);
    pos.values[3] = bias;
    pos
}

fn begin(ctx: usize, image: Image, bias: usize, n: usize) -> UserPosition {
    let pos = launch(ctx, image, bias);
    begin_bound(ctx, pos, bias, n)
}

fn finish(ctx: usize, mut pos: UserPosition, n: usize) {
    unsafe { kern_miri_set_root_page_table(root(ctx)) };
    let (nr, [indirect, foreign, tls, function, nested, extra]) = next_syscall(ctx, &mut pos);
    assert_eq!([nr, indirect, foreign, tls], [11, 2 * n + ctx, n + ctx, 7 + ctx]);
    assert_eq!(nested, n + ctx);
    assert_eq!(extra, 104);
    let bias = pos.values[3];
    assert!((BASE + bias..BASE + bias + 4096).contains(&function));
    unsafe { kern_miri_user_end(ctx) };
}

pub fn run(images: &[Image]) {
    let [a, b] = *images else { panic!() };
    assert_eq!(a.1, b.1);
    assert_ne!(a.0, b.0);
    for ctx in 1..=3 {
        prepare(ctx);
    }
    let first = begin(1, a, 0, 10);
    let second = begin(2, b, 0, 20);
    let third = begin(3, a, 0, 10);
    finish(2, second, 20);
    finish(1, first, 10);
    finish(3, third, 10);
    // Replace a stopped process without ending the context beforehand.
    let _old = begin(1, a, 0, 10);
    finish(1, begin(1, b, 0x4000, 20), 20);
    // Bind ctx 2 on CPU 0, then step it on CPU 1 (cross-thread exec_bind).
    unsafe { kern_miri_u_exec_bind(2, b.0.as_ptr(), b.0.len(), 0) };
    SECOND.set(b).unwrap();
    smp::start_with_stack(1, other_cpu, 0, LINEAR + 0x0620_0000);
    let pos = begin(1, a, 0, 10);
    // CPU 1 completed its first trap while CPU 0 was inside alpha.
    wait(1);
    finish(1, pos, 10);
    STEP.store(2, Ordering::Release);
    wait(3);
}

#[path = "../../../../../dev/test_utils/smp.rs"]
mod smp;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
static SECOND: OnceLock<Image> = OnceLock::new();
static STEP: AtomicUsize = AtomicUsize::new(0);

fn wait(step: usize) {
    while STEP.load(Ordering::Acquire) != step {
        std::hint::spin_loop();
    }
}
fn other_cpu(_: usize) {
    let (_, pc) = *SECOND.get().unwrap();
    unsafe { kern_miri_set_root_page_table(root(2)) };
    let pos = UserPosition { pc, sp: BASE + 0xe000 + 16 * 2, tls: BASE + 0xf000, values: [0; 4] };
    let second = begin_bound(2, pos, 0, 20);
    STEP.store(1, Ordering::Release);
    wait(2);
    finish(2, second, 20);
    STEP.store(3, Ordering::Release);
}

// A foreign declaration in an image must never fall back to this export.
#[unsafe(no_mangle)]
pub extern "C" fn kernel_only() -> usize {
    42
}
