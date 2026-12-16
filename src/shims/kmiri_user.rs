//! KMiri: a user program as a script of system calls.
//!
//! Where a kernel natively returns to user mode, its port layer calls
//! `kern_miri_user_step(prev_ret, out)`, and KMiri takes the next step of the
//! `[[user.step]]` script of its config (`kern_miri_user_script()` tells
//! whether the config has one). The call returns what the user program does
//! next:
//!
//! - 0, a system call: `out[0]` is its number and `out[1..7]` are its six
//!   arguments. `prev_ret` of the next call is its return value.
//! - 1, a page fault on a user access: `out[0]` is the address, `out[1]` is 1
//!   for a write, and `out[2]` is 1 if the page was present (a protection
//!   fault). After the kernel handled it, the next call retries the access.
//! - 2, the program ran for a while without entering the kernel. The CPU is
//!   in user mode all that time, with interrupts on: the port layer lets the
//!   interrupts that became pending in (they enter the kernel from user mode)
//!   and calls again.
//! - 3, on a machine without a page table: the program accesses `out[1]`
//!   bytes at `out[0]`, a write if `out[2]` is 1. Whether user mode may is up
//!   to the machine's memory protection, which the port layer models (a
//!   RISC-V PMP): it calls again with `prev_ret` 1 if the access is allowed,
//!   and KMiri makes it; if not, the access faults as the hardware's would,
//!   and a later call retries it.
//!
//! `prev_ret` is the first register in which the kernel returns to user mode
//! (the result of a system call), and when the port layer calls, `out[0..3]`
//! hold the next three, for a kernel whose system calls return several values
//! (Tock's `a1`..`a3`); ports with one result leave them 0. The step that
//! made the system call names them `$name`, `$name.1`, `$name.2`, `$name.3`.
//! The registers the program starts with, at the first call, are `$start`,
//! `$start.1`, `$start.2`, `$start.3` (Tock's process memory layout).
//!
//! The process, its threads, its file table and its address space are the
//! kernel's own objects. Only what the user program itself would compute is
//! scripted. A step is one of
//!
//! - `nr = N, args = [...]`: a system call. An argument is an integer
//!   (decimal, `0x`, `0o`, maybe negative; up to 64 bits) or `$name`,
//!   `$name+off`, `$name-off`: the return value of the earlier step called
//!   `name`.
//!   `expect`, in the same syntax, checks the return value; it may start
//!   with `>=`, `>`, `<=`, `<` or `!=` (signed) for a test that only bounds
//!   the result (a file descriptor is `>= 0`). Where the kernel returns in
//!   several registers, `expect` may be a list: its checks go to the return
//!   value and then the further registers, in order.
//! - `write = "<addr>", data = "<bytes>"`: the program writes `data` to its
//!   memory.
//! - `check = "<addr>", data = "<bytes>"`: the program reads its memory and
//!   compares it with `data`.
//!
//!   The bytes of a `write` or `check` are the text `data`, or
//!   `hex = "<hex digits>"` for bytes that are no text (a structure). A
//!   `check` can have `mask = "<hex digits>"`, as long as the bytes: only the
//!   bits set in it are compared (the file type bits of a mode). Or they are
//!   `value = "<integer or $name>"` with `size = 1, 2, 4 or 8`: a value in
//!   little endian, such as a pid the program puts into a structure.
//! - `load = "<addr>", size = N, name = "<name>"`: the program reads an
//!   integer of N bytes (little endian, zero-extended) from its memory and
//!   later steps use it as `$name`: a file descriptor that `pipe` wrote to
//!   memory. An `expect` checks it as it checks a return value.
//! - `run = "<nanoseconds>"`: the program computes for that long: the
//!   machine's time moves on by it (in the machine's ticks, `clock.rs`). Without such a step the program takes no
//!   time, and a timer never fires while the CPU is in user mode.
//!
//! A system call or a `load` with a `name` can have `default = "<integer>"`,
//! for a kernel with Linux's system call ABI: the program is one of
//! syzkaller's (`tool/syz2kmiri`), which uses a result only if its call
//! succeeded. If the system call fails (returns -4095 to -1), `$name` is the
//! default. A `load` with a `default` takes place only if the last system call
//! succeeded, as syz-executor copies results out only of a call that
//! succeeded; otherwise `$name` is the default.
//!
//! The steps are in the config as `[[user.step]]`, or in the file of
//! `[user] program`: steps as `[[step]]` in a `.toml` file, or a program of
//! syzkaller in a `.syz` file, which a converter turns into steps when the
//! config is read (`mirch/config_toml.rs`).
//!
//! A user access goes through the current page table with the permissions of
//! user mode (`PageTable::user_walk`); without them the step is a page fault
//! for the kernel to handle. Without a page table, the port layer decides
//! (event 3). The memory must be untyped pages, as the frames
//! of a user address space are. The script must end with the program's exit:
//! running past its end is an error. Only one user thread is scripted.

use std::collections::BTreeMap;

use rustc_abi::Size;

use crate::*;

/// Where the script is.
#[derive(Default, Debug)]
pub struct UserScript {
    next: usize,
    pending: Option<Pending>,
    values: BTreeMap<String, u64>,
    /// The step whose access the port layer allowed (`Pending::Access`).
    allowed: Option<usize>,
    /// The last system call failed (Linux's ABI: see `default`).
    failed: bool,
}

/// A Linux system call failed: it returned -4095 to -1.
fn linux_error(ret: u64) -> bool {
    (-4095..=-1).contains(&(ret as i64))
}

/// Where the bytes of one page of a user access of the script live.
#[derive(Clone, Copy)]
enum UserBytes {
    /// In the interpreter allocation of a kernel object, through this pointer.
    Allocation(Pointer),
    /// As raw bytes of the simulated physical memory, at this address.
    Physical(usize),
}

#[derive(Debug, Clone, Copy)]
enum Pending {
    /// The system call of this step has not returned yet.
    Syscall(usize),
    /// The access of this step faulted; it is retried.
    Fault(usize),
    /// The port layer decides whether the access of this step is allowed.
    Access(usize),
}

/// What the user program does next.
pub enum UserEvent {
    Syscall([u64; 7]),
    PageFault { addr: u64, write: bool, present: bool },
    Ran,
    Access { addr: u64, len: u64, write: bool },
}

fn parse_int(s: &str) -> Result<i64, String> {
    let (neg, digits) = match s.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    // Up to 64 bits: a register of a 64-bit kernel, such as an address
    // above `i64::MAX`.
    let value = if let Some(hex) = digits.strip_prefix("0x") {
        u64::from_str_radix(hex, 16)
    } else if let Some(oct) = digits.strip_prefix("0o") {
        u64::from_str_radix(oct, 8)
    } else {
        digits.parse()
    }
    .map_err(|err| format!("bad integer `{s}` in the user script: {err}"))? as i64;
    Ok(if neg { value.wrapping_neg() } else { value })
}

fn eval(expr: &str, values: &BTreeMap<String, u64>) -> Result<u64, String> {
    let expr = expr.trim();
    let Some(rest) = expr.strip_prefix('$') else {
        return parse_int(expr).map(|v| v as u64);
    };
    let (name, off) = match rest.find(['+', '-']) {
        Some(i) => (&rest[..i], parse_int(&rest[i..])?),
        None => (rest, 0),
    };
    let base = *values
        .get(name)
        .ok_or_else(|| format!("the user script refers to `${name}`, which no earlier step is called"))?;
    Ok(base.wrapping_add(off as u64))
}

/// `expect`: an optional comparison, then a value.
fn eval_expect(expr: &str, values: &BTreeMap<String, u64>) -> Result<(&'static str, u64), String> {
    let expr = expr.trim();
    for op in [">=", "<=", "!=", "==", ">", "<"] {
        if let Some(rest) = expr.strip_prefix(op) {
            return Ok((op, eval(rest, values)?));
        }
    }
    Ok(("==", eval(expr, values)?))
}

/// Whether `got` passes `expect`.
fn expect_holds<'tcx>(
    expect: &str,
    got: u64,
    values: &BTreeMap<String, u64>,
) -> InterpResult<'tcx, Result<(), String>> {
    let (op, want) = match eval_expect(expect, values) {
        Ok(v) => v,
        Err(err) => throw_unsup_format!("{err}"),
    };
    let (g, w) = (got as i64, want as i64);
    let ok = match op {
        "==" => g == w,
        "!=" => g != w,
        ">=" => g >= w,
        "<=" => g <= w,
        ">" => g > w,
        _ => g < w,
    };
    interp_ok(if ok {
        Ok(())
    } else if op == "==" {
        Err(format!("{w}"))
    } else {
        Err(format!("{op} {w}"))
    })
}

fn eval_step<'tcx>(expr: &str, values: &BTreeMap<String, u64>) -> InterpResult<'tcx, u64> {
    match eval(expr, values) {
        Ok(value) => interp_ok(value),
        Err(err) => throw_unsup_format!("{err}"),
    }
}

impl<'tcx> EvalContextExt<'tcx> for crate::MiriInterpCx<'tcx> {}
pub trait EvalContextExt<'tcx>: crate::MiriInterpCxExt<'tcx> {
    /// `kern_miri_user_step`: see the module documentation.
    fn kmiri_user_step(&mut self, prev_ret: u64, more: [u64; 3]) -> InterpResult<'tcx, UserEvent> {
        let this = self.eval_context_mut();
        let Some(steps) =
            this.machine.kmiri_toml.as_ref().and_then(|toml| toml.user()).map(|u| u.step.clone())
        else {
            throw_unsup_format!(
                "the kernel entered user mode, but the KMiri config has no `[[user.step]]` script"
            );
        };
        // The kernel returns to user mode: its references to user memory end.
        this.end_user_views()?;
        let mut st = std::mem::take(&mut *this.machine.user_script.borrow_mut());
        let name_regs = |values: &mut BTreeMap<String, u64>, name: &str| {
            values.insert(name.to_string(), prev_ret);
            for (k, value) in more.into_iter().enumerate() {
                values.insert(format!("{name}.{}", k + 1), value);
            }
        };
        if st.next == 0 && st.pending.is_none() && !st.values.contains_key("start") {
            name_regs(&mut st.values, "start");
        }
        match st.pending.take() {
            Some(Pending::Syscall(i)) => {
                let step = &steps[i];
                if more == [0; 3] {
                    eprintln!("[kmiri user] step {i}: returned {}", prev_ret as i64);
                } else {
                    eprintln!(
                        "[kmiri user] step {i}: returned {} ({:#x}, {:#x}, {:#x})",
                        prev_ret as i64, more[0], more[1], more[2]
                    );
                }
                if let Some(name) = &step.name {
                    name_regs(&mut st.values, name);
                }
                st.failed = linux_error(prev_ret);
                if let (Some(name), Some(default), true) = (&step.name, &step.default, st.failed) {
                    let default = eval_step(default, &st.values)?;
                    st.values.insert(name.clone(), default);
                }
                let checks = step.expect.as_ref().map_or(&[][..], |e| e.checks());
                if checks.len() > 4 {
                    throw_unsup_format!(
                        "user script step {i}: `expect` has {} checks, for at most four registers",
                        checks.len()
                    );
                }
                let regs = [prev_ret, more[0], more[1], more[2]];
                for (reg, (expect, got)) in checks.iter().zip(regs).enumerate() {
                    if let Err(want) = expect_holds(expect, got, &st.values)? {
                        let which =
                            if reg == 0 { String::new() } else { format!(" in register {reg}") };
                        throw_machine_stop!(TerminationInfo::Abort(format!(
                            "user script step {i}: system call {} returned {}{which}, expected {want}",
                            step.nr.unwrap_or(0),
                            got as i64,
                        )));
                    }
                }
            }
            Some(Pending::Fault(i)) => st.next = i,
            Some(Pending::Access(i)) => {
                st.next = i;
                if prev_ret != 0 {
                    st.allowed = Some(i);
                }
            }
            None => {}
        }
        loop {
            let i = st.next;
            let Some(step) = steps.get(i) else {
                throw_unsup_format!(
                    "the kernel returned to user mode after the last step of the user script, which must end with the program's exit"
                );
            };
            if let Some(run) = &step.run {
                if step.nr.is_some() || step.write.is_some() || step.check.is_some() || step.load.is_some() {
                    throw_unsup_format!(
                        "user script step {i}: a step has exactly one of `nr`, `write`, `check`, `load` and `run`"
                    );
                }
                let nanos = eval_step(run, &st.values)?;
                let now = this.machine.time_now();
                let blocks = this.machine.basic_block_count;
                let ticks = this.machine.clock.ticks_from_nanos(nanos);
                this.machine.clock.set(now.saturating_add(ticks), blocks);
                // A device whose time has come acts before the next basic block.
                this.machine.next_device_event = 0;
                eprintln!("[kmiri user] step {i}: ran for {nanos} ns");
                st.next = i + 1;
                *this.machine.user_script.borrow_mut() = st;
                return interp_ok(UserEvent::Ran);
            }
            if step.default.is_some() && (step.name.is_none() || (step.nr.is_none() && step.load.is_none())) {
                throw_unsup_format!(
                    "user script step {i}: a `default` belongs to a system call or a `load` with a `name`"
                );
            }
            if let Some(nr) = step.nr {
                if step.args.len() > 6 || step.write.is_some() || step.check.is_some() || step.load.is_some() {
                    throw_unsup_format!(
                        "user script step {i}: a system call has at most 6 arguments and no `write`, `check` or `load`"
                    );
                }
                let mut regs = [0u64; 7];
                regs[0] = nr;
                for (k, arg) in step.args.iter().enumerate() {
                    regs[k + 1] = eval_step(arg, &st.values)?;
                }
                eprintln!(
                    "[kmiri user] step {i}: syscall {nr}({})",
                    regs[1..=step.args.len()].iter().map(|v| format!("{v:#x}")).collect::<Vec<_>>().join(", ")
                );
                st.pending = Some(Pending::Syscall(i));
                st.next = i + 1;
                *this.machine.user_script.borrow_mut() = st;
                return interp_ok(UserEvent::Syscall(regs));
            }
            let (addr, write, load) = match (&step.write, &step.check, &step.load) {
                (Some(addr), None, None) => (addr, true, false),
                (None, Some(addr), None) => (addr, false, false),
                (None, None, Some(addr)) => (addr, false, true),
                _ => throw_unsup_format!(
                    "user script step {i}: a step has exactly one of `nr`, `write`, `check`, `load` and `run`"
                ),
            };
            let size = match step.size {
                None => None,
                Some(n @ (1 | 2 | 4 | 8)) => Some(n as usize),
                Some(n) => throw_unsup_format!("user script step {i}: `size` is 1, 2, 4 or 8, not {n}"),
            };
            if load && (step.data.is_some() || step.hex.is_some() || step.value.is_some() || step.mask.is_some() || size.is_none() || step.name.is_none()) {
                throw_unsup_format!(
                    "user script step {i}: a `load` has a `size` and a `name`, and no bytes of its own"
                );
            }
            if load && st.failed && let Some(default) = &step.default {
                let default = eval_step(default, &st.values)?;
                eprintln!("[kmiri user] step {i}: skipped, as the last system call failed");
                st.values.insert(step.name.clone().unwrap(), default);
                st.next = i + 1;
                continue;
            }
            if !load && (step.value.is_some() != size.is_some()) {
                throw_unsup_format!(
                    "user script step {i}: `value` and `size` go together"
                );
            }
            if !load && (step.name.is_some() || step.expect.is_some()) {
                throw_unsup_format!(
                    "user script step {i}: `name` and `expect` belong to a system call or a `load`"
                );
            }
            let addr = eval_step(addr, &st.values)?;
            let unhex = |what: &str, digits: &str| -> Result<Vec<u8>, String> {
                let digits: Vec<u8> = digits.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
                if digits.len() % 2 != 0 || !digits.iter().all(u8::is_ascii_hexdigit) {
                    return Err(format!(
                        "user script step {i}: `{what}` is an even number of hex digits"
                    ));
                }
                Ok(digits
                    .chunks(2)
                    .map(|d| u8::from_str_radix(std::str::from_utf8(d).unwrap(), 16).unwrap())
                    .collect())
            };
            let data: Vec<u8> = match (&step.data, &step.hex) {
                _ if load => vec![0; size.unwrap()],
                (None, None) if step.value.is_some() => {
                    let value = eval_step(step.value.as_ref().unwrap(), &st.values)?;
                    value.to_le_bytes()[..size.unwrap()].to_vec()
                }
                _ if step.value.is_some() => throw_unsup_format!(
                    "user script step {i}: the bytes are one of `data`, `hex` and `value`"
                ),
                (Some(_), Some(_)) => throw_unsup_format!(
                    "user script step {i}: the bytes are either `data` or `hex`, not both"
                ),
                (_, Some(hex)) => match unhex("hex", hex) {
                    Ok(bytes) => bytes,
                    Err(err) => throw_unsup_format!("{err}"),
                },
                (data, None) => data.as_deref().unwrap_or("").as_bytes().to_vec(),
            };
            let mask: Option<Vec<u8>> = match &step.mask {
                None => None,
                Some(_) if write => throw_unsup_format!(
                    "user script step {i}: `mask` belongs to a `check`"
                ),
                Some(mask) => match unhex("mask", mask) {
                    Ok(bytes) if bytes.len() == data.len() => Some(bytes),
                    Ok(_) => throw_unsup_format!(
                        "user script step {i}: `mask` is as long as the bytes it masks"
                    ),
                    Err(err) => throw_unsup_format!("{err}"),
                },
            };
            let data = &data[..];
            let paging = mirch::physical_mem().page_table().is_some();
            if !paging && st.allowed != Some(i) {
                eprintln!(
                    "[kmiri user] step {i}: asks to {} {} bytes at {addr:#x}",
                    if write { "write" } else { "read" },
                    data.len()
                );
                st.pending = Some(Pending::Access(i));
                *this.machine.user_script.borrow_mut() = st;
                return interp_ok(UserEvent::Access { addr, len: data.len() as u64, write });
            }
            st.allowed = None;
            // Translate every page first, so that an access is all or nothing.
            let page = mirch::page_size() as u64;
            let mut chunks = Vec::new();
            let mut done = 0u64;
            while done < data.len() as u64 {
                let vaddr = addr + done;
                let n = (page - vaddr % page).min(data.len() as u64 - done);
                // Without a page table the port layer allowed the access above.
                let walk = match mirch::physical_mem().page_table() {
                    Some(pt) => pt.user_walk(vaddr as usize, write),
                    None => Ok(vaddr as usize),
                };
                if let Err(present) = walk {
                    eprintln!(
                        "[kmiri user] step {i}: page fault at {vaddr:#x} ({}, {})",
                        if write { "write" } else { "read" },
                        if present { "present" } else { "not present" }
                    );
                    st.pending = Some(Pending::Fault(i));
                    *this.machine.user_script.borrow_mut() = st;
                    return interp_ok(UserEvent::PageFault { addr: vaddr, write, present });
                }
                // A page that the kernel announced as an object (see
                // `kern_miri_object_born`) is an interpreter allocation, which
                // owns its bytes: the access goes through it, as an access of
                // the kernel through a pointer cast from an integer does
                // (`kernel_copy`). Any other page holds raw bytes.
                let ptr = Pointer::new(Some(Provenance::Wildcard), Size::from_bytes(vaddr));
                let at = if this.ptr_try_get_alloc_id(ptr, n as i64).is_ok() {
                    this.check_ptr_access(ptr, Size::from_bytes(n), CheckInAllocMsg::MemoryAccess)?;
                    UserBytes::Allocation(ptr)
                } else {
                    UserBytes::Physical(mirch::untyped_paddr(this, vaddr as usize, n as usize, write)?)
                };
                chunks.push((done as usize, at, n as usize));
                done += n;
            }
            let mut loaded = Vec::new();
            for (off, at, n) in chunks {
                if write {
                    match at {
                        UserBytes::Allocation(ptr) =>
                            this.write_bytes_ptr(ptr, data[off..off + n].iter().copied())?,
                        UserBytes::Physical(paddr) =>
                            mirch::physical_write_bytes(paddr, &data[off..off + n], this)?,
                    }
                } else {
                    let got = match at {
                        UserBytes::Allocation(ptr) =>
                            this.read_bytes_ptr_strip_provenance(ptr, Size::from_bytes(n))?.to_vec(),
                        // SAFETY: `untyped_paddr` checked that the bytes lie in
                        // the simulated physical memory.
                        UserBytes::Physical(paddr) =>
                            unsafe { std::slice::from_raw_parts(mirch::paddr_to_mem(paddr), n) }.to_vec(),
                    };
                    if load {
                        loaded.extend_from_slice(&got);
                        continue;
                    }
                    let want = &data[off..off + n];
                    let same = match &mask {
                        None => got == want,
                        Some(mask) => (0..n).all(|k| (got[k] ^ want[k]) & mask[off + k] == 0),
                    };
                    if !same {
                        let show = |bytes: &[u8]| {
                            if step.hex.is_some() || step.value.is_some() {
                                bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
                            } else {
                                format!("{:?}", String::from_utf8_lossy(bytes))
                            }
                        };
                        throw_machine_stop!(TerminationInfo::Abort(format!(
                            "user script step {i}: memory at {:#x} holds {}, expected {}{}",
                            addr + off as u64,
                            show(&got),
                            show(want),
                            if mask.is_some() { " (under the mask)" } else { "" }
                        )));
                    }
                }
            }
            if load {
                let mut bytes = [0u8; 8];
                bytes[..loaded.len()].copy_from_slice(&loaded);
                let value = u64::from_le_bytes(bytes);
                eprintln!("[kmiri user] step {i}: loaded {} from {} bytes at {addr:#x}", value as i64, loaded.len());
                if let Some(expect) = &step.expect {
                    let [expect] = expect.checks() else {
                        throw_unsup_format!("user script step {i}: a `load` has one value to check")
                    };
                    if let Err(want) = expect_holds(expect, value, &st.values)? {
                        throw_machine_stop!(TerminationInfo::Abort(format!(
                            "user script step {i}: memory at {addr:#x} holds {}, expected {want}",
                            value as i64,
                        )));
                    }
                }
                st.values.insert(step.name.clone().unwrap(), value);
                st.next = i + 1;
                continue;
            }
            eprintln!(
                "[kmiri user] step {i}: {} {} bytes at {addr:#x}",
                if write { "wrote" } else { "checked" },
                data.len()
            );
            st.next = i + 1;
        }
    }
}

