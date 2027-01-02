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


if __name__ == "__main__":
    unittest.main()
