#!/usr/bin/env python3
"""Build independent rlibs or run a synthetic root over existing artifacts."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import struct
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
FLAGS = ["--edition=2024", "--crate-type=rlib", "--cfg=miri", "-Zalways-encode-mir",
         "-Zmir-preserve-ub", "-Zmir-opt-level=0", "-Ccodegen-units=1",
         "-Zmir-enable-passes=-CheckAlignment,-CheckNull,-CheckEnums,-ReferencePropagation,-GVN"]


def rustc(out, sysroot, name, source, *args):
    subprocess.run(["rustc", *FLAGS, "--sysroot", sysroot, "--out-dir", out,
                    "--crate-name", name, source, *args], check=True)


def build_dep(out, sysroot, name, source):
    rustc(out, sysroot, name, source, "--emit=obj,link")


def build_image(out, sysroot, name, source, deps=()):
    # Derive the ID before embedding it. Include all Rust input files, including
    # modules outside the directory containing the image's crate root.
    wrapper = out / f"{name}.rs"
    if wrapper.resolve() == source.resolve():
        raise ValueError("keep image sources outside the artifact directory")
    start = f"__kmiri_img_{name}__start"
    dep_args = []
    for dep in deps:
        dep_args.extend(["--extern", f"{dep}={out}/lib{dep}.rlib"])
    code = f"""#![feature(thread_local)]
#![allow(unused_features)]
#[path = {json.dumps(str(source.resolve()))}]
mod program;
#[unsafe(export_name = "{start}")]
#[unsafe(link_section = ".kmiri_start")]
pub fn start(sp: usize) {{ program::start(sp) }}
pub struct KmiriImageDescriptor {{
    pub build_id: [u8; 20],
    pub start: fn(usize),
}}
"""
    wrapper.write_text(code)
    rustc(out, sysroot, name, wrapper, "--emit=dep-info", *dep_args)
    digest = hashlib.sha256(subprocess.check_output(["rustc", "-vV"]))
    digest.update((HERE / "image.ld").read_bytes())
    digest.update(repr(FLAGS).encode())
    for line in (out / f"{name}.d").read_text().splitlines():
        if line.endswith(":"):
            digest.update(Path(line[:-1].replace("\\ ", " ")).read_bytes())
    for dep in deps:
        digest.update((out / f"{dep}.o").read_bytes())
    build_id = digest.digest()[:20]
    wrapper.write_text(code + f"""
#[used]
pub static DESCRIPTOR: KmiriImageDescriptor =
    KmiriImageDescriptor {{ build_id: {list(build_id)}, start }};
""")
    rustc(out, sysroot, name, wrapper, "--emit=obj,link", *dep_args)
    # The ELF carries layout and data. Foreign calls (including Mirch shims)
    # are resolved by the MIR interpreter, never by the host dynamic linker.
    link_objs = [out / f"{name}.o", *(out / f"{dep}.o" for dep in deps)]
    subprocess.run(["ld", "-T", HERE / "image.ld", "-e", start, "--unresolved-symbols=ignore-all",
                    "--build-id=0x" + build_id.hex(), "-o", out / name, *link_objs], check=True)
    (out / f"{name}.id").write_text(build_id.hex())
    (out / f"{name}.deps").write_text(json.dumps(list(deps)))


def run(out, sysroot, config, images):
    root = ["extern crate kernel;", 'unsafe extern "Rust" {',
            '    fn kern_miri_user_register(id: *const u8, len: usize, start: fn(usize));',
            '}', 'fn main() {']
    toml = config.read_text()
    args = ["-L", f"dependency={out}", "--extern", f"kernel={out}/libkernel.rlib"]
    seen_deps = set()
    table = []
    for name in images:
        build_id = (out / f"{name}.id").read_text()
        if not re.fullmatch("[0-9a-f]{40}", build_id):
            raise ValueError(f"invalid build ID for {name}")
        deps_file = out / f"{name}.deps"
        deps = json.loads(deps_file.read_text()) if deps_file.exists() else []
        for dep in deps:
            if dep not in seen_deps:
                seen_deps.add(dep)
                args.extend(["--extern", f"{dep}={out}/lib{dep}.rlib"])
        with (out / name).open("rb") as elf:
            entry = struct.unpack_from("<Q", elf.read(32), 24)[0]
        args.extend(["--extern", f"{name}={out}/lib{name}.rlib"])
        root.append(f"    extern crate {name};")
        root.append(f"    let d = &{name}::DESCRIPTOR;")
        root.append("    unsafe { kern_miri_user_register(d.build_id.as_ptr(), d.build_id.len(), d.start) };")
        table.append(f"({name}::DESCRIPTOR.build_id, {entry})")
        deps_toml = f"rlib_deps = {json.dumps(deps)}\n" if deps else ""
        toml += f"""
[[user.binary]]
name = "{name}"
build_id = "{build_id}"
rlib_crate = "{name}"
{deps_toml}elf_path = "{name}"
"""
    root.append("    kernel::run(&[" + ", ".join(table) + "]);\n}")
    (out / "root.rs").write_text("\n".join(root) + "\n")
    (out / "machine.toml").write_text(toml)
    env = os.environ.copy()
    lib = subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip() + "/lib"
    env["LD_LIBRARY_PATH"] = lib + ":" + env.get("LD_LIBRARY_PATH", "")
    return subprocess.call([env.get("MIRI", ROOT / "target/debug/miri"), "--sysroot", sysroot,
                            "--edition=2024", "-Zmiri-seed=0", "-Zmiri-tree-borrows",
                            "-Zmiri-permissive-provenance", f"-Zkmiri-toml={out}/machine.toml",
                            *args, out / "root.rs"], env=env)


def crate_name(name):
    if not re.fullmatch("[a-z][a-z0-9_]*", name) or name in {"kernel", "root"}:
        raise argparse.ArgumentTypeError("expected a lowercase user crate name")
    return name


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("kernel").add_argument("source", type=Path)
    dep = commands.add_parser("dep")
    dep.add_argument("name", type=crate_name)
    dep.add_argument("source", type=Path)
    image = commands.add_parser("image")
    image.add_argument("name", type=crate_name)
    image.add_argument("source", type=Path)
    image.add_argument("--dep", action="append", default=[], type=crate_name)
    root = commands.add_parser("run")
    root.add_argument("config", type=Path)
    root.add_argument("images", nargs="+", type=crate_name)
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    toolchain = subprocess.check_output(["rustup", "show", "active-toolchain"], text=True).split()[0]
    sysroot = os.environ.get("MIRI_SYSROOT", Path.home() / ".cache/miri" / toolchain)
    if args.command == "kernel":
        rustc(out, sysroot, "kernel", args.source)
    elif args.command == "dep":
        build_dep(out, sysroot, args.name, args.source)
    elif args.command == "image":
        build_image(out, sysroot, args.name, args.source, args.dep)
    else:
        return run(out, sysroot, args.config, args.images)


if __name__ == "__main__":
    sys.exit(main())
