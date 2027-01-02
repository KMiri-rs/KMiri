"""Phase 1 integration tests. Run from kmiri with the matching Miri sysroot."""
import hashlib
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
PASS = ROOT / "tests/pass/kmiri/auxiliary/images"
FAIL = ROOT / "tests/fail/kmiri/auxiliary/images"


def stamp(path):
    return path.stat().st_mtime_ns, hashlib.sha256(path.read_bytes()).digest()


class Images(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        base = Path.home() / "tmp/agents"
        base.mkdir(parents=True, exist_ok=True)
        tmp = tempfile.TemporaryDirectory(dir=base)
        cls.addClassCleanup(tmp.cleanup)
        cls.out = Path(tmp.name)
        cls.driver = [sys.executable, HERE / "images.py", "--out", cls.out]
        cls.build("kernel", PASS / "kernel.rs")
        for name in ("alpha", "beta"):
            cls.build("image", name, PASS / f"{name}.rs")

    @classmethod
    def build(cls, *args):
        subprocess.run([*cls.driver, *args], cwd=ROOT, check=True)

    def interpret(self, *errors):
        result = subprocess.run([*self.driver, "run", PASS / "machine.toml", "alpha", "beta"],
                                cwd=ROOT, capture_output=True, text=True, timeout=60)
        log = result.stdout + result.stderr
        if errors:
            self.assertNotEqual(result.returncode, 0, log)
            for text in errors:
                self.assertIn(text, log)
        else:
            self.assertEqual(result.returncode, 0, log)
            self.assertEqual(log.count("syscall 11("), 6, log)
            self.assertRegex(log, r"alpha::program::common::switch_here .*moved=true")
            self.assertLess(log.index("flow 6: syscall 10"), log.index("flow 5: syscall 10"), log)

    def replace(self, name, source):
        self.addCleanup(self.build, "image", name, PASS / f"{name}.rs")
        self.build("image", name, FAIL / source)

    def test_interleaving_exec_and_smp(self):
        self.interpret()

    def test_no_kernel_fallback(self):
        self.replace("alpha", "unbound.rs")
        self.interpret("unbound image function kernel_only")

    def test_stale_rlib(self):
        elf = (self.out / "beta").read_bytes()
        build_id = (self.out / "beta.id").read_bytes()
        self.replace("beta", "beta_ub.rs")
        (self.out / "beta").write_bytes(elf)
        (self.out / "beta.id").write_bytes(build_id)
        self.interpret("mismatched rlib build ID for beta")

    def test_wrong_elf(self):
        image = self.out / "alpha"
        self.addCleanup(image.write_bytes, image.read_bytes())
        image.write_bytes((self.out / "beta").read_bytes())
        self.interpret("ELF build ID mismatch for alpha")

    def check_ub(self, name, other, diagnostic):
        kernel = self.out / "libkernel.rlib"
        unchanged = self.out / f"lib{other}.rlib"
        before = stamp(kernel), stamp(unchanged)
        source = f"{name}_ub.rs"
        self.replace(name, source)
        self.interpret("user program error", diagnostic, f"{source}:3:", f"{name}::program::start")
        self.assertEqual((stamp(kernel), stamp(unchanged)), before)

    def test_alpha_ub(self):
        self.check_ub("alpha", "beta", "end of the allocation")

    def test_beta_ub(self):
        self.check_ub("beta", "alpha", "uninitialized memory")

    def test_shared_dep_crate(self):
        base = Path.home() / "tmp/agents"
        with tempfile.TemporaryDirectory(dir=base) as tmpdir:
            tmp = Path(tmpdir)
            out = tmp / "out"
            src = tmp / "src"
            src.mkdir()
            (src / "dep_lib.rs").write_text("""
static mut SHARED: usize = 100;
static mut LAZY_PATCH: usize = 0x1111;
#[unsafe(no_mangle)]
pub extern "C" fn dep_bump(delta: usize) -> usize {
    unsafe {
        SHARED += delta;
        SHARED
    }
}
pub fn lazy_addr() -> usize {
    (&raw const LAZY_PATCH).addr()
}
pub fn read_lazy() -> usize {
    unsafe { LAZY_PATCH }
}
""")
            (src / "alpha.rs").write_text("""
unsafe extern "Rust" {
    fn kern_miri_u_call(nr: usize, args: *const usize, ret: *mut usize);
    fn kern_miri_u_child(func: fn(*mut u8), data: *const u8, size: usize);
}
unsafe extern "C" {
    fn dep_bump(delta: usize) -> usize;
}
#[repr(align(16))]
struct Buf([u8; 16]);
fn worker(_data: *mut u8) {
    let v = dep_lib::dep_bump(50);
    unsafe { kern_miri_u_call(21, [v, 0, 0, 0, 0, 0].as_ptr(), [0; 4].as_mut_ptr()) };
}
pub fn start(sp: usize) {
    if sp == 0x4000_e010 {
        let buf = Buf([0; 16]);
        unsafe { kern_miri_u_child(worker, buf.0.as_ptr(), 16) };
        unsafe { kern_miri_u_call(19, [0; 6].as_ptr(), [0; 4].as_mut_ptr()) };
    }
    let first = dep_lib::dep_bump(1);
    let second = unsafe { dep_bump(10) };
    let lazy = dep_lib::read_lazy();
    let addr = dep_lib::lazy_addr();
    unsafe {
        kern_miri_u_call(20, [first, second, lazy, addr, 0, 0].as_ptr(), [0; 4].as_mut_ptr())
    };
}
""")
            (src / "beta.rs").write_text("""
unsafe extern "Rust" {
    fn kern_miri_u_call(nr: usize, args: *const usize, ret: *mut usize);
}
unsafe extern "C" {
    fn dep_bump(delta: usize) -> usize;
}
pub fn start(_sp: usize) {
    let first = dep_lib::dep_bump(2);
    let second = unsafe { dep_bump(10) };
    unsafe { kern_miri_u_call(20, [first, second, 0, 0, 0, 0].as_ptr(), [0; 4].as_mut_ptr()) };
}
""")
            (src / "kernel.rs").write_text(f"""
#[allow(unsafe_op_in_unsafe_fn)]
#[path = "{ROOT / 'dev/test_utils/physical_copy.rs'}"]
mod memory;
#[path = "{ROOT / 'dev/test_utils/user_step.rs'}"]
mod user_step;
use memory::*;
use user_step::{{UserPosition, next_syscall}};
unsafe extern "Rust" {{
    fn kern_miri_u_exec_bind(ctx: usize, id: *const u8, len: usize, bias: usize);
    fn kern_miri_user_thread(parent: usize, child: usize);
    fn kern_miri_user_end(ctx: usize);
}}
type Image = ([u8; 20], usize);
const BASE: usize = 0x4000_0000;
fn root(ctx: usize) -> usize {{ PT + ctx * 0x4000 }}
fn prepare(ctx: usize) {{
    let pt = root(ctx);
    let frame = SRC + 0x200000 * ctx;
    unsafe {{
        kern_miri_alloc_pages(pt, 3);
        kern_miri_pool_born(at(KERNEL + pt), 3 * 4096, 4096);
        kern_miri_alloc_pages(frame, 16);
        at(KERNEL + pt + 256 * 8).cast::<usize>().write(0x81);
        at(KERNEL + pt).cast::<usize>().write((pt + 4096) | 7);
        at(KERNEL + pt + 4096 + 8).cast::<usize>().write((pt + 8192) | 7);
        at(KERNEL + pt + 8192).cast::<usize>().write(frame | 0x87);
    }}
}}
pub fn run(images: &[Image]) {{
    let [a, b] = *images else {{ panic!() }};
    prepare(1);
    unsafe {{
        kern_miri_set_root_page_table(root(1));
        kern_miri_u_exec_bind(1, a.0.as_ptr(), a.0.len(), 0);
    }}
    let mut pos1 = UserPosition {{ pc: a.1, sp: BASE + 0xe000, tls: BASE + 0xf000, values: [0; 4] }};
    let (nr, [first, second, lazy, lazy_va, ..]) = next_syscall(1, &mut pos1);
    assert_eq!([nr, first, second, lazy], [20, 101, 111, 0x1111]);
    unsafe {{ kern_miri_user_end(1) }};

    prepare(2);
    unsafe {{
        kern_miri_set_root_page_table(root(2));
        kern_miri_u_exec_bind(2, b.0.as_ptr(), b.0.len(), 0);
    }}
    let mut pos2 = UserPosition {{ pc: b.1, sp: BASE + 0xe000, tls: BASE + 0xf000, values: [0; 4] }};
    let (nr, [first, second, ..]) = next_syscall(2, &mut pos2);
    assert_eq!([nr, first, second], [20, 102, 112]);
    unsafe {{ kern_miri_user_end(2) }};

    // Exercise lazy static prior-write preservation and multi-thread exec teardown.
    prepare(3);
    unsafe {{
        kern_miri_set_root_page_table(root(3));
        kern_miri_u_exec_bind(3, a.0.as_ptr(), a.0.len(), 0);
    }}
    let mut pos3 = UserPosition {{ pc: a.1, sp: BASE + 0xe010, tls: BASE + 0xf000, values: [0; 4] }};
    let (nr, _) = next_syscall(3, &mut pos3);
    assert_eq!(nr, 19);
    unsafe {{
        let patched = 0x7777usize.to_ne_bytes();
        assert_eq!(
            kern_miri_copy(at(lazy_va), patched.as_ptr(), patched.len(), core::ptr::null_mut()),
            patched.len(),
        );
        kern_miri_user_thread(3, 4);
    }}
    let mut pos4 = UserPosition {{ pc: pos3.pc, sp: BASE + 0xd000, tls: BASE + 0xc000, values: [0; 4] }};
    let (nr, [v, ..]) = next_syscall(4, &mut pos4);
    assert_eq!([nr, v], [21, 150]);

    pos3.values[0] = 4;
    let (nr, [first, second, lazy, ..]) = next_syscall(3, &mut pos3);
    assert_eq!([nr, first, second, lazy], [20, 151, 161, 0x7777]);

    // Exec-replace ctx 3 while sibling thread ctx 4 is still alive on root(3).
    unsafe {{ kern_miri_u_exec_bind(3, b.0.as_ptr(), b.0.len(), 0) }};
    let mut pos3_exec = UserPosition {{ pc: b.1, sp: BASE + 0xe000, tls: BASE + 0xf000, values: [0; 4] }};
    let (nr, [first, second, ..]) = next_syscall(3, &mut pos3_exec);
    assert_eq!([nr, first, second], [20, 102, 112]);
    unsafe {{ kern_miri_user_end(3) }};
}}
""")
            drv = [sys.executable, HERE / "images.py", "--out", out]
            subprocess.run([*drv, "kernel", src / "kernel.rs"], cwd=ROOT, check=True)
            subprocess.run([*drv, "dep", "dep_lib", src / "dep_lib.rs"], cwd=ROOT, check=True)
            for name in ("alpha", "beta"):
                subprocess.run(
                    [*drv, "image", name, src / f"{name}.rs", "--dep", "dep_lib"],
                    cwd=ROOT, check=True,
                )
            result = subprocess.run(
                [*drv, "run", PASS / "machine.toml", "alpha", "beta"],
                cwd=ROOT, capture_output=True, text=True, timeout=60,
            )
            log = result.stdout + result.stderr
            self.assertEqual(result.returncode, 0, log)


if __name__ == "__main__":
    unittest.main()
