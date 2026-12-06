use std::path::Path;
use std::process::Command;
use std::{env, fs};

#[cfg(miri)]
compile_error!("`miri` cfg should not be set in build script");

fn main() {
    // Cargo calls `miri --print=cfg` to populate the `CARGO_CFG_*` env vars.
    // Make sure that the "miri" flag is not set since we are building a procedural macro crate.
    assert!(env::var_os("CARGO_CFG_MIRI").is_none());

    // Probe the compiler as proc-macro2's build script does: with `RUSTC_WRAPPER`, `RUSTC` and
    // `--target $TARGET`, which for this host crate is the host. The probe must build for the host
    // even when Miri interprets another target, whose sysroot has no `proc_macro`.
    let out_dir = env::var("OUT_DIR").unwrap();
    let probe = Path::new(&out_dir).join("probe.rs");
    fs::write(&probe, "extern crate proc_macro;\npub use proc_macro::Span;\n").unwrap();
    let wrapper = env::var_os("RUSTC_WRAPPER").filter(|wrapper| !wrapper.is_empty());
    let rustc = env::var_os("RUSTC").unwrap();
    let mut cmd = Command::new(wrapper.as_ref().unwrap_or(&rustc));
    if wrapper.is_some() {
        cmd.arg(&rustc);
    }
    let status = cmd
        .args(["--edition=2021", "--crate-name=probe", "--crate-type=lib", "--emit=metadata"])
        .arg("--out-dir")
        .arg(&out_dir)
        .arg("--target")
        .arg(env::var_os("TARGET").unwrap())
        .arg(&probe)
        .status()
        .unwrap();
    assert!(status.success(), "a compiler probe for this host crate failed");
}
