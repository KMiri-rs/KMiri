//! KMiri: a user program as a script of system calls.
//!
//! Where a kernel natively returns to user mode, its port layer calls
//! `kern_miri_user_step(ctx, pc, prev_ret, out)`, and KMiri takes the next
//! step of the user program that runs there, from the `[user]` steps of its
//! config. The call returns what the user program does next:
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
//! - 4, the program returns from a function that the kernel called (a signal
//!   handler) to `*pc`: the port layer does to the user registers what the
//!   return instruction does besides setting the program counter (x86-64
//!   `ret`: it pops the return address, so the stack pointer goes up by 8)
//!   and calls again.
//!
//! # Which program takes the step
//!
//! A program that runs is a set of user registers and an address space, which
//! the kernel keeps for it; where the program is, is its program counter. So
//! the steps do as a program does: `*pc` is the program counter of the user
//! context that the kernel resumes, as the kernel has it, and KMiri sets it
//! to the position of the step that it returns. Each step of each program
//! that runs has a position of its own, an address that stands for the
//! instruction of that step (a system call instruction, or the one that
//! accesses memory). The port layer keeps it as the hardware would (on x86
//! the `syscall` instruction saves the address after it, 2 bytes on).
//!
//! What the kernel does with user contexts then works on the steps without
//! KMiri hearing of it. It switches between tasks: each resumes with its own
//! position. It forks: the kernel copies the registers of the parent, so the
//! child arrives at the position of the parent's fork, with the result 0. For
//! that the step of the fork names the steps of the child (`child = "name"`,
//! a `[[child]]` table): KMiri starts them there, with the values (`$name`)
//! that the parent had when it forked, as the child has a copy of the
//! parent's memory.
//!
//! Where the kernel sets the program counter itself, it is no position of
//! KMiri's. `ctx` is the port layer's name for the user context (any number
//! that tells the kernel's tasks or processes apart). A context that already
//! takes steps goes on with them: the kernel calls back into the program, as
//! Tock does for an upcall, whose arguments are the results of the `yield`
//! step. A context that is new starts a program: the first one starts the
//! first program of the config, the next one the second (several programs
//! are a list of files in `[user] program`; Tock loads several processes).
//! Which process a kernel runs first is up to its scheduler, so the config
//! can tell where each program's binary starts (`entry`, the address that
//! the kernel takes from the binary it loaded): a context that the kernel
//! resumes at the entry of a program starts that program, also when the
//! context took steps before: the kernel restarts its process, or the program
//! replaced itself with that one (`execve`: the kernel loads the binary and
//! resumes the context at its entry; the new program has none of the values
//! of the one before, as it has none of its memory).
//!
//! A thread is a child too: the kernel creates it as it forks (`clone` with
//! `CLONE_VM`), with the copied registers and the result 0, in the address
//! space of the parent. Its steps know the values of the parent at the
//! `clone`; later ones of either side the other sees only through the kernel
//! (a pipe, the thread id that the kernel clears at the thread's exit, a
//! futex). Threads that synchronise in user memory alone (a lock or a flag
//! that the other side polls) do what no kernel decides, and are no steps.
//!
//! The kernel also calls functions of the program: a signal handler. Its
//! steps are a `[[handler]]` table, and a step gives its address as
//! `@name` (in the `sigaction` that installs it). That address is no step's:
//! where the kernel resumes a context at it, the handler starts, with the
//! values of the program that the context ran so far, and the arguments of
//! the kernel's call as `$arg`, `$arg.1`, `$arg.2` (the signal number, the
//! addresses of its `siginfo` and `ucontext`). On the way in, `out[3..6]` hold
//! those registers (x86-64: `rdi`, `rsi`, `rdx`). The handler returns as a
//! function does (a `ret` step, which names where it returns to): to the code
//! whose address the program gave the kernel for that (x86-64:
//! `sa_restorer`), another `[[handler]]` table, whose step is the return to
//! the kernel (`rt_sigreturn`). The kernel finds its signal frame on the user
//! stack as the return left it, and resumes the program where the signal
//! came, at the program counter that it saved: the program goes on with its
//! steps. A handler that leaves by `siglongjmp` instead just goes on with the
//! steps that follow in it. A system call that a signal interrupted, the
//! kernel may restart: it moves the program counter back onto the system call
//! instruction, and the program makes the call again.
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
//!   `name`; or `@name`, the address of the `[[handler]]` called `name`.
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
//! - `run = "<nanoseconds>"`: the program computes for that long (in the
//!   machine's ticks, `clock.rs`). Its CPU stays in user mode meanwhile,
//!   executing nothing of the kernel, while the other CPUs go on as they do
//!   at the same time on a machine: the time it takes is the time they take
//!   (`MiriMachine::start_user_run`). An interrupt that comes in that time
//!   takes the CPU out of user mode (`kern_miri_user_step` returns 2 for the
//!   kernel to let it in): the program has computed until then, and computes
//!   the rest of the time when the kernel returns to it, on whichever CPU.
//!   Without such a step the program takes no time, and a timer never fires
//!   while the CPU is in user mode. With the interrupts of `[irq]` off,
//!   nothing can take the CPU out of user mode: the time moves on by the whole
//!   run at once.
//!
//! The steps follow one another, but the program may look at what the kernel
//! gave it and take another way: a step can have a `label`, a step with a
//! check (`expect`, `check`) can say where the program goes on when the check
//! fails (`else = "<label>"`), and any step where it goes on after it
//! (`then = "<label>"`). That is how a program waits for something in a loop:
//! it calls the kernel again until the result is what it waits for.
//!
//! The steps are in the config as `[[user.step]]`, or as `[[step]]` in the
//! file that `[user] program` names (`mirch/config_toml.rs`); the steps of a
//! child are `[[user.child]]` there, or `[[child]]` in the file, each with a
//! `name` and its own `[[user.child.step]]` or `[[child.step]]` tables, and
//! those of a handler likewise `[[user.handler]]` or `[[handler]]`.
//!
//! A user access goes through the current page table with the permissions of
//! user mode (`PageTable::user_walk`); without them the step is a page fault
//! for the kernel to handle. Without a page table, the port layer decides
//! (event 3). The memory is untyped pages, as the frames of a user address
//! space are, or an object of the kernel that the program has mapped.
//!
//! # Data races
//!
//! The program runs as the task that calls for its step, in user mode: its
//! accesses are that thread's, after what the task did in the kernel before.
//! To the data race detector an access of the program to an object of the
//! kernel is what a relaxed atomic access of each byte would be
//! (`GlobalState::set_user_act`): a non-atomic access of the kernel on
//! another CPU that is not synchronized with it is a data race, an atomic one
//! is not (the kernel loads with an atomic load what a program may write at
//! any time), whatever the sizes of the two. Two programs race with each
//! other as they like: that is theirs. Nor does a program race with a copy of
//! the kernel that may fault (`kern_miri_copy` with a fault record). Untyped pages are no objects of Rust,
//! and the detector does not see them. The steps of a program, and those of a child,
//! must end with its exit: running past their end is an error.

use std::collections::BTreeMap;

use rustc_abi::Size;

use crate::*;

/// The first program position KMiri gives out (see the module documentation):
/// an address of user mode on every machine, below 2 GiB for a 32-bit one.
const USER_PC_BASE: u64 = 0x6b6d_0000;
/// The room of one step, as an instruction: the kernel may move the program
/// counter inside it (past a system call instruction, or back to it).
const USER_PC_STEP: u64 = 16;
/// The address of `[[handler]]` n of program p is
/// `USER_HANDLER_BASE + (p * USER_HANDLERS + n) * USER_PC_STEP`, below the
/// first program position.
const USER_HANDLER_BASE: u64 = 0x6b6c_0000;
const USER_HANDLERS: u64 = 256;

/// The address of `[[handler]]` `n` of program `program`.
fn handler_addr(program: usize, n: usize) -> u64 {
    USER_HANDLER_BASE + (program as u64 * USER_HANDLERS + n as u64) * USER_PC_STEP
}

/// The program and the `[[handler]]` whose address `pc` is.
fn handler_at(pc: u64) -> Option<(usize, usize)> {
    let off = pc.checked_sub(USER_HANDLER_BASE)?;
    if off % USER_PC_STEP != 0 || pc >= USER_PC_BASE {
        return None;
    }
    let n = off / USER_PC_STEP;
    Some(((n / USER_HANDLERS) as usize, (n % USER_HANDLERS) as usize))
}

/// Where the user programs are.
#[derive(Default, Debug)]
pub struct UserScript {
    /// One for each user context that takes steps.
    cursors: Vec<Cursor>,
    /// How many programs of the config have started.
    started: usize,
    /// How many program positions the cursors have.
    positions: u64,
    /// The cursor that took the last step in each user context.
    last: BTreeMap<u64, usize>,
}

/// Where one user context is in its list of steps.
#[derive(Debug)]
pub struct Cursor {
    /// The program of the config, and its list (`UserProgramToml::steps`).
    program: usize,
    list: usize,
    /// What the port layer calls the user context.
    ctx: u64,
    /// The program position of step 0 is `USER_PC_BASE + base * USER_PC_STEP`,
    /// and the list has `len` steps.
    base: u64,
    len: u64,
    next: usize,
    pending: Option<Pending>,
    values: BTreeMap<String, u64>,
    /// The step whose access the port layer allowed (`Pending::Access`).
    allowed: Option<usize>,
    /// For a step with a `child` whose system call was made: the values then,
    /// which the child starts with, until it takes its first step.
    forks: BTreeMap<usize, BTreeMap<String, u64>>,
    /// The `run` step under way and the ticks of it that are left: an
    /// interrupt took the CPU out of user mode before its end.
    run: Option<(usize, u64)>,
}

/// A program that computes in user mode (`run`) on a CPU, which is halted
/// meanwhile (`MiriMachine::start_user_run`).
#[derive(Debug, Clone, Copy)]
pub struct UserRun {
    /// Its cursor (`UserScript::cursors`).
    pub cursor: usize,
    /// When it began to compute, and when it is done if nothing interrupts it.
    pub start: u64,
    pub end: u64,
    /// When it stopped: an interrupt woke the CPU, or the time was over.
    pub stopped: Option<u64>,
}

impl UserScript {
    fn new_cursor(
        &mut self,
        program: usize,
        list: usize,
        len: usize,
        ctx: u64,
        values: BTreeMap<String, u64>,
    ) -> usize {
        let len = len as u64;
        self.cursors.push(Cursor {
            program,
            list,
            ctx,
            base: self.positions,
            len,
            next: 0,
            pending: None,
            values,
            allowed: None,
            forks: BTreeMap::new(),
            run: None,
        });
        self.positions += len.max(1);
        self.cursors.len() - 1
    }

    /// The cursor and the step that the program position `pc` is of, if
    /// KMiri gave it out.
    fn at(&self, pc: u64) -> Option<(usize, usize)> {
        let position = pc.checked_sub(USER_PC_BASE)? / USER_PC_STEP;
        let k = self.cursors.iter().position(|c| (c.base..c.base + c.len).contains(&position))?;
        Some((k, (position - self.cursors[k].base) as usize))
    }
}

/// Names the registers the kernel returned in: `$name`, `$name.1`, ...
fn name_regs(values: &mut BTreeMap<String, u64>, name: &str, prev_ret: u64, more: [u64; 3]) {
    values.insert(name.to_string(), prev_ret);
    for (k, value) in more.into_iter().enumerate() {
        values.insert(format!("{name}.{}", k + 1), value);
    }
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
    /// The function of these steps returned.
    Return,
}

/// What the user program does next.
pub enum UserEvent {
    Syscall([u64; 7]),
    PageFault { addr: u64, write: bool, present: bool },
    Ran,
    Access { addr: u64, len: u64, write: bool },
    /// The program returns from a function to this address.
    Return(u64),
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
    if expr.starts_with('@') {
        return values.get(expr).copied().ok_or_else(|| {
            format!("the user script refers to `{expr}`, but no `[[handler]]` is called so")
        });
    }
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

/// Where the program goes on after step `i`: if its check failed (`failed`
/// says what the program saw), at its `else`, or the run stops there;
/// otherwise at its `then`, or the next step.
fn go_on<'tcx>(
    steps: &[crate::mirch::UserStepToml],
    i: usize,
    who: &str,
    failed: Option<String>,
) -> InterpResult<'tcx, usize> {
    let step = &steps[i];
    // `UserProgramToml::check` made sure that the labels are there.
    let label = |label: &str| steps.iter().position(|s| s.label.as_deref() == Some(label)).unwrap();
    match (failed, &step.otherwise) {
        (None, _) => interp_ok(step.then.as_deref().map_or(i + 1, label)),
        (Some(what), Some(otherwise)) => {
            let j = label(otherwise);
            eprintln!("[kmiri user] {who}step {i}: {what}: goes on at step {j}");
            interp_ok(j)
        }
        (Some(what), None) =>
            throw_machine_stop!(TerminationInfo::Abort(format!(
                "user script {who}step {i}: {what}"
            ))),
    }
}

impl<'tcx> EvalContextExt<'tcx> for crate::MiriInterpCx<'tcx> {}
pub trait EvalContextExt<'tcx>: crate::MiriInterpCxExt<'tcx> {
    /// `kern_miri_user_step`: see the module documentation. Returns what the
    /// program does next, and its program position then.
    fn kmiri_user_step(
        &mut self,
        ctx: u64,
        pc: u64,
        prev_ret: u64,
        more: [u64; 3],
        args: [u64; 3],
    ) -> InterpResult<'tcx, (UserEvent, u64)> {
        let this = self.eval_context_mut();
        // The kernel returns to user mode: its references to user memory end.
        this.end_user_views()?;
        let mut all = std::mem::take(&mut *this.machine.user_script.borrow_mut());
        // What the programs whose run stopped computed: from its start until
        // it stopped. A CPU that is still halted runs its program on.
        for cpu in 0..this.machine.user_runs.len() {
            let Some(run) = this.machine.user_runs[cpu] else { continue };
            let stopped = match run.stopped {
                Some(time) => time,
                None if this.machine.threads.is_cpu_halted(cpu) => continue,
                None => this.machine.time_now(),
            };
            if let Some((_, left)) = &mut all.cursors[run.cursor].run {
                *left = left.saturating_sub(stopped.min(run.end).saturating_sub(run.start));
            }
            this.machine.user_runs[cpu] = None;
        }
        let result = this.kmiri_user_resume(&mut all, ctx, pc, prev_ret, more, args);
        *this.machine.user_script.borrow_mut() = all;
        result
    }

    /// Finds the cursor of the user context that the kernel resumes, or makes
    /// it (a program that starts, or the child of a fork), and takes its next
    /// step.
    fn kmiri_user_resume(
        &mut self,
        all: &mut UserScript,
        ctx: u64,
        pc: u64,
        prev_ret: u64,
        more: [u64; 3],
        args: [u64; 3],
    ) -> InterpResult<'tcx, (UserEvent, u64)> {
        let this = self.eval_context_mut();
        let Some(programs) = this
            .machine
            .kmiri_toml
            .as_ref()
            .and_then(|toml| toml.user())
            .map(|user| user.programs.clone())
            .filter(|programs| !programs.is_empty())
        else {
            throw_unsup_format!(
                "the kernel entered user mode, but the KMiri config has no `[[user.step]]` script"
            );
        };
        // The one program of a config logs as it did in earlier versions.
        let who = |all: &UserScript, k: usize| {
            let cursor = &all.cursors[k];
            match (k, cursor.list) {
                (0, _) if programs.len() == 1 => String::new(),
                (_, 0) => format!("program {} ", cursor.program),
                (_, list) => format!("{}[{k}] ", programs[cursor.program].list_name(list)),
            }
        };
        // The addresses of the program's handlers, as `@name`.
        let handlers = |values: &mut BTreeMap<String, u64>, program: usize| -> InterpResult<'tcx> {
            let handler = &programs[program].handler;
            if !handler.is_empty()
                && (handler_addr(program, 0) >= USER_PC_BASE
                    || handler.len() as u64 > USER_HANDLERS)
            {
                throw_unsup_format!(
                    "user program {program}: at most {USER_HANDLERS} `[[handler]]` tables, in the first programs of the config"
                );
            }
            for (n, h) in handler.iter().enumerate() {
                values.insert(format!("@{}", h.name), handler_addr(program, n));
            }
            interp_ok(())
        };
        let k = match all.at(pc) {
            // The kernel copied the registers of a context that was in a
            // fork, and resumes the copy with the result 0: the child.
            Some((parent, i))
                if prev_ret == 0
                    && all.cursors[parent].ctx != ctx
                    && all.cursors[parent].forks.contains_key(&i) =>
            {
                let values = all.cursors[parent].forks.remove(&i).unwrap();
                let program = all.cursors[parent].program;
                let step = &programs[program].steps(all.cursors[parent].list)[i];
                let list = programs[program].child_list(step.child.as_deref().unwrap()).unwrap();
                let k = all.new_cursor(program, list, programs[program].steps(list).len(), ctx, values);
                // In the child, the result of the fork is 0.
                if let Some(name) = &step.name {
                    name_regs(&mut all.cursors[k].values, name, prev_ret, more);
                }
                eprintln!(
                    "[kmiri user] {}starts: the child of {}step {i}",
                    who(all, k),
                    who(all, parent)
                );
                k
            }
            Some((k, i)) => {
                let cursor = &mut all.cursors[k];
                cursor.ctx = ctx;
                // The kernel moved the program counter back onto the system
                // call instruction (one that a signal interrupted): the
                // program makes the call again.
                if matches!(cursor.pending, Some(Pending::Syscall(p)) if p == i)
                    && pc == USER_PC_BASE + (cursor.base + i as u64) * USER_PC_STEP
                {
                    cursor.pending = None;
                    cursor.next = i;
                    eprintln!(
                        "[kmiri user] {}step {i}: the kernel restarts the system call",
                        who(all, k)
                    );
                }
                k
            }
            // The kernel calls a handler of the program, in the context.
            None if handler_at(pc).is_some_and(|(program, n)| {
                n < programs.get(program).map_or(0, |p| p.handler.len())
            }) =>
            {
                let (program, n) = handler_at(pc).unwrap();
                let Some(&from) = all.last.get(&ctx) else {
                    throw_unsup_format!(
                        "the kernel calls the handler `{}` in a user context ({ctx:#x}) that took no step",
                        programs[program].handler[n].name
                    );
                };
                // The steps of `from` returned to it, or the kernel calls it.
                let returned = matches!(all.cursors[from].pending, Some(Pending::Return));
                let mut values = all.cursors[from].values.clone();
                if !returned {
                    name_regs(&mut values, "arg", args[0], [args[1], args[2], 0]);
                }
                let list = programs[program].handler_list(n);
                let k =
                    all.new_cursor(program, list, programs[program].steps(list).len(), ctx, values);
                let caller = who(all, from);
                let caller = if caller.is_empty() { "the program" } else { caller.trim_end() };
                if returned {
                    eprintln!("[kmiri user] {}starts: {caller} returns to it", who(all, k));
                } else {
                    eprintln!(
                        "[kmiri user] {}starts: the kernel calls it in {caller}",
                        who(all, k)
                    );
                }
                k
            }
            // The kernel set the program counter itself: to the entry of a
            // program, which starts there; or a context that already takes
            // steps goes on with them, and a new one starts the next program.
            None => {
                let at_entry = programs.iter().position(|program| program.entry == Some(pc));
                let known = all.last.get(&ctx).copied();
                match (at_entry, known) {
                    (None, Some(k))
                        if matches!(all.cursors[k].pending, Some(Pending::Return)) =>
                    {
                        throw_unsup_format!(
                            "user script {}returns to {pc:#x}, the address of no `[[handler]]` table",
                            who(all, k)
                        );
                    }
                    (None, Some(k)) => k,
                    _ => {
                        let program = match at_entry {
                            Some(program) => program,
                            None => {
                                let next = (all.started..programs.len())
                                    .find(|&program| programs[program].entry.is_none());
                                let Some(program) = next else {
                                    throw_unsup_format!(
                                        "the kernel runs a user program in a new context ({ctx:#x}, at {pc:#x}), which is the entry of none of the {} user program(s) of the KMiri config, and those without an entry have all started",
                                        programs.len()
                                    );
                                };
                                all.started = program + 1;
                                program
                            }
                        };
                        let mut values = BTreeMap::new();
                        name_regs(&mut values, "start", prev_ret, more);
                        handlers(&mut values, program)?;
                        let k = all.new_cursor(program, 0, programs[program].step.len(), ctx, values);
                        if !who(all, k).is_empty() {
                            eprintln!("[kmiri user] {}starts", who(all, k));
                        }
                        k
                    }
                }
            }
        };
        all.last.insert(ctx, k);
        let who = who(all, k);
        let cursor = &mut all.cursors[k];
        let steps = programs[cursor.program].steps(cursor.list);
        let (event, i) = this.kmiri_cursor_step(steps, &who, cursor, prev_ret, more)?;
        if let (UserEvent::Ran, Some((_, left))) = (&event, cursor.run) {
            this.machine.start_user_run(k, left);
        }
        if matches!(event, UserEvent::Syscall(_)) && steps[i].child.is_some() {
            cursor.forks.insert(i, cursor.values.clone());
        }
        let at = match event {
            UserEvent::Return(to) => to,
            _ => USER_PC_BASE + (cursor.base + i as u64) * USER_PC_STEP,
        };
        interp_ok((event, at))
    }

    /// The next step of one cursor: what its program does next, and which
    /// step that is.
    fn kmiri_cursor_step(
        &mut self,
        steps: &[crate::mirch::UserStepToml],
        who: &str,
        st: &mut Cursor,
        prev_ret: u64,
        more: [u64; 3],
    ) -> InterpResult<'tcx, (UserEvent, usize)> {
        let this = self.eval_context_mut();
        match st.pending.take() {
            Some(Pending::Syscall(i)) => {
                let step = &steps[i];
                if more == [0; 3] {
                    eprintln!("[kmiri user] {who}step {i}: returned {}", prev_ret as i64);
                } else {
                    eprintln!(
                        "[kmiri user] {who}step {i}: returned {} ({:#x}, {:#x}, {:#x})",
                        prev_ret as i64, more[0], more[1], more[2]
                    );
                }
                if let Some(name) = &step.name {
                    name_regs(&mut st.values, name, prev_ret, more);
                }
                let checks = step.expect.as_ref().map_or(&[][..], |e| e.checks());
                if checks.len() > 4 {
                    throw_unsup_format!(
                        "user script {who}step {i}: `expect` has {} checks, for at most four registers",
                        checks.len()
                    );
                }
                let regs = [prev_ret, more[0], more[1], more[2]];
                let mut failed = None;
                for (reg, (expect, got)) in checks.iter().zip(regs).enumerate() {
                    if let Err(want) = expect_holds(expect, got, &st.values)? {
                        let which =
                            if reg == 0 { String::new() } else { format!(" in register {reg}") };
                        failed = Some(format!(
                            "system call {} returned {}{which}, expected {want}",
                            step.nr.unwrap_or(0),
                            got as i64,
                        ));
                        break;
                    }
                }
                st.next = go_on(steps, i, who, failed)?;
            }
            Some(Pending::Fault(i)) => st.next = i,
            Some(Pending::Return) => {}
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
                    "the kernel returned to user mode after the last step of the user script{}, which must end with the program's exit",
                    if who.is_empty() { String::new() } else { format!(" ({})", who.trim_end()) }
                );
            };
            let kinds = [
                step.nr.is_some(),
                step.write.is_some(),
                step.check.is_some(),
                step.load.is_some(),
                step.run.is_some(),
                step.ret.is_some(),
            ];
            if kinds.iter().filter(|&&kind| kind).count() > 1 {
                throw_unsup_format!(
                    "user script {who}step {i}: a step has exactly one of `nr`, `write`, `check`, `load`, `run` and `ret`"
                );
            }
            if let Some(to) = &step.ret {
                let to = eval_step(to, &st.values)?;
                eprintln!("[kmiri user] {who}step {i}: returns to {to:#x}");
                st.pending = Some(Pending::Return);
                st.next = go_on(steps, i, who, None)?;
                return interp_ok((UserEvent::Return(to), i));
            }
            if let Some(run) = &step.run {
                let nanos = eval_step(run, &st.values)?;
                if this.machine.irq_config.enabled() {
                    let left = match st.run {
                        Some((j, left)) if j == i => left,
                        _ => this.machine.clock.ticks_from_nanos(nanos),
                    };
                    if left > 0 {
                        // The caller halts the CPU until the run is over or an
                        // interrupt comes; then the kernel resumes this step.
                        st.run = Some((i, left));
                        return interp_ok((UserEvent::Ran, i));
                    }
                    st.run = None;
                    eprintln!("[kmiri user] {who}step {i}: ran for {nanos} ns");
                    st.next = go_on(steps, i, who, None)?;
                    continue;
                }
                let now = this.machine.time_now();
                let blocks = this.machine.basic_block_count;
                let ticks = this.machine.clock.ticks_from_nanos(nanos);
                this.machine.clock.set(now.saturating_add(ticks), blocks);
                // A device whose time has come acts before the next basic block.
                this.machine.next_device_event = 0;
                eprintln!("[kmiri user] {who}step {i}: ran for {nanos} ns");
                st.next = go_on(steps, i, who, None)?;
                return interp_ok((UserEvent::Ran, i));
            }
            if let Some(nr) = step.nr {
                if step.args.len() > 6 || step.write.is_some() || step.check.is_some() || step.load.is_some() {
                    throw_unsup_format!(
                        "user script {who}step {i}: a system call has at most 6 arguments and no `write`, `check` or `load`"
                    );
                }
                let mut regs = [0u64; 7];
                regs[0] = nr;
                for (k, arg) in step.args.iter().enumerate() {
                    regs[k + 1] = eval_step(arg, &st.values)?;
                }
                eprintln!(
                    "[kmiri user] {who}step {i}: syscall {nr}({})",
                    regs[1..=step.args.len()].iter().map(|v| format!("{v:#x}")).collect::<Vec<_>>().join(", ")
                );
                st.pending = Some(Pending::Syscall(i));
                st.next = i + 1;
                return interp_ok((UserEvent::Syscall(regs), i));
            }
            let (addr, write, load) = match (&step.write, &step.check, &step.load) {
                (Some(addr), None, None) => (addr, true, false),
                (None, Some(addr), None) => (addr, false, false),
                (None, None, Some(addr)) => (addr, false, true),
                _ =>
                    throw_unsup_format!(
                        "user script {who}step {i}: a step has exactly one of `nr`, `write`, `check`, `load`, `run` and `ret`"
                    ),
            };
            let size = match step.size {
                None => None,
                Some(n @ (1 | 2 | 4 | 8)) => Some(n as usize),
                Some(n) => throw_unsup_format!("user script {who}step {i}: `size` is 1, 2, 4 or 8, not {n}"),
            };
            if load && (step.data.is_some() || step.hex.is_some() || step.value.is_some() || step.mask.is_some() || size.is_none() || step.name.is_none()) {
                throw_unsup_format!(
                    "user script {who}step {i}: a `load` has a `size` and a `name`, and no bytes of its own"
                );
            }
            if !load && (step.value.is_some() != size.is_some()) {
                throw_unsup_format!(
                    "user script {who}step {i}: `value` and `size` go together"
                );
            }
            if !load && (step.name.is_some() || step.expect.is_some()) {
                throw_unsup_format!(
                    "user script {who}step {i}: `name` and `expect` belong to a system call or a `load`"
                );
            }
            let addr = eval_step(addr, &st.values)?;
            let unhex = |what: &str, digits: &str| -> Result<Vec<u8>, String> {
                let digits: Vec<u8> = digits.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
                if digits.len() % 2 != 0 || !digits.iter().all(u8::is_ascii_hexdigit) {
                    return Err(format!(
                        "user script {who}step {i}: `{what}` is an even number of hex digits"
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
                    "user script {who}step {i}: the bytes are one of `data`, `hex` and `value`"
                ),
                (Some(_), Some(_)) => throw_unsup_format!(
                    "user script {who}step {i}: the bytes are either `data` or `hex`, not both"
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
                    "user script {who}step {i}: `mask` belongs to a `check`"
                ),
                Some(mask) => match unhex("mask", mask) {
                    Ok(bytes) if bytes.len() == data.len() => Some(bytes),
                    Ok(_) => throw_unsup_format!(
                        "user script {who}step {i}: `mask` is as long as the bytes it masks"
                    ),
                    Err(err) => throw_unsup_format!("{err}"),
                },
            };
            let data = &data[..];
            let paging = mirch::physical_mem().page_table().is_some();
            if !paging && st.allowed != Some(i) {
                eprintln!(
                    "[kmiri user] {who}step {i}: asks to {} {} bytes at {addr:#x}",
                    if write { "write" } else { "read" },
                    data.len()
                );
                st.pending = Some(Pending::Access(i));
                return interp_ok((UserEvent::Access { addr, len: data.len() as u64, write }, i));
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
                        "[kmiri user] {who}step {i}: page fault at {vaddr:#x} ({}, {})",
                        if write { "write" } else { "read" },
                        if present { "present" } else { "not present" }
                    );
                    st.pending = Some(Pending::Fault(i));
                    return interp_ok((UserEvent::PageFault { addr: vaddr, write, present }, i));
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
            let mut mismatch = None;
            for (off, at, n) in chunks {
                if write {
                    match at {
                        UserBytes::Allocation(ptr) => {
                            this.set_user_act(true);
                            let written =
                                this.write_bytes_ptr(ptr, data[off..off + n].iter().copied());
                            this.set_user_act(false);
                            written?
                        }
                        UserBytes::Physical(paddr) =>
                            mirch::physical_write_bytes(paddr, &data[off..off + n], this)?,
                    }
                } else {
                    let got = match at {
                        UserBytes::Allocation(ptr) => {
                            this.set_user_act(true);
                            let read = this
                                .read_bytes_ptr_strip_provenance(ptr, Size::from_bytes(n))
                                .map(|bytes| bytes.to_vec());
                            this.set_user_act(false);
                            read?
                        }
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
                        mismatch = Some(format!(
                            "memory at {:#x} holds {}, expected {}{}",
                            addr + off as u64,
                            show(&got),
                            show(want),
                            if mask.is_some() { " (under the mask)" } else { "" }
                        ));
                        break;
                    }
                }
            }
            if load {
                let mut bytes = [0u8; 8];
                bytes[..loaded.len()].copy_from_slice(&loaded);
                let value = u64::from_le_bytes(bytes);
                eprintln!("[kmiri user] {who}step {i}: loaded {} from {} bytes at {addr:#x}", value as i64, loaded.len());
                let mut failed = None;
                if let Some(expect) = &step.expect {
                    let [expect] = expect.checks() else {
                        throw_unsup_format!("user script {who}step {i}: a `load` has one value to check")
                    };
                    if let Err(want) = expect_holds(expect, value, &st.values)? {
                        failed = Some(format!(
                            "memory at {addr:#x} holds {}, expected {want}",
                            value as i64
                        ));
                    }
                }
                st.values.insert(step.name.clone().unwrap(), value);
                st.next = go_on(steps, i, who, failed)?;
                continue;
            }
            if mismatch.is_none() {
                eprintln!(
                    "[kmiri user] {who}step {i}: {} {} bytes at {addr:#x}",
                    if write { "wrote" } else { "checked" },
                    data.len()
                );
            }
            st.next = go_on(steps, i, who, mismatch)?;
        }
    }
}
