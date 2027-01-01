//! Runs that share their beginning (`[snapshot]`, `src/snapshot.rs`): each branch
//! must take exactly the steps of a run that is alone from the start.
//!
//! A case is run once with branches, which record a hash of every step and of the
//! memory at the end, and then once for each branch with `only`. The two must
//! agree in the hashes, the output and the exit status. The programs are in
//! `tests/snapshot/`.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::{env, thread};

use regex::{Captures, Regex};

/// A program and a config with branches.
#[derive(Default)]
struct Case {
    name: &'static str,
    program: &'static str,
    /// The config without `[snapshot]`.
    config: String,
    /// The `[snapshot]` table, without `dir`, `steps` and `only`.
    snapshot: &'static str,
    /// The `[[snapshot.branch]]` tables.
    branches: String,
    /// Each branch, and how it ends.
    ends: Vec<(String, End)>,
    /// So many of the branches end in memory that no other one has.
    different: usize,
    flags: &'static [&'static str],
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum End {
    Passes,
    /// With an error whose message contains this.
    Error(&'static str),
    /// Either.
    Any,
    /// The point of the branch is never reached.
    NotReached,
}

use End::{Any, Error, NotReached, Passes};

const RAM: &str = "page_table = false\ntotal_mem_size = 0x8000000\n";
const PAGING: &str = "total_mem_size = 0x8000000\n";
const SMP: &str = "page_table = false\ntotal_mem_size = 0x8000000\n[smp]\nnum_cpus = 2\nswitch_rate = 0.05\nseed = 0\n";
const USER: &str = "total_mem_size = 0x08000000
[[memory_map]]
base = 0
len = 0x07000000
kind = \"usable\"
[[memory_map]]
base = 0x07000000
len = 0x01000000
kind = \"reserved\"
";
const BOOTED: &str = "function = \"booted\"\nblock = 0\n";

/// The entries for an interrupt before each statement of `read_slot`, before the
/// second call once more, at the place of the first entry once more, and at a block
/// that the function does not have.
fn read_slot_injects(mode: &str) -> String {
    let entry = |block: usize, statement: usize, occurrence: usize| {
        format!(
            "[[irq.inject]]\nfunction = \"read_slot\"\nblock = {block}\nstatement = {statement}\noccurrence = {occurrence}\n{mode}\n"
        )
    };
    let mut entries: String = (0..8).map(|i| entry(0, i, 1)).collect();
    entries += &entry(0, 0, 2);
    entries += &entry(0, 0, 1);
    entries += &entry(9, 0, 1);
    entries
}

/// What becomes of them: the pointer is in use at statements 4 and 5.
fn read_slot_ends() -> Vec<(String, End)> {
    (0..11)
        .map(|i| {
            let end = match i {
                4 | 5 => Error("has been freed"),
                10 => NotReached,
                _ => Passes,
            };
            (format!("inject-{i}"), end)
        })
        .collect()
}

fn cases() -> Vec<Case> {
    let ends = |ends: &[(&str, End)]| ends.iter().map(|&(name, end)| (name.into(), end)).collect();
    let round = |name: &str, occurrence: usize| {
        format!(
            "[[snapshot.branch]]\nname = \"{name}\"\n[[snapshot.branch.inject]]\nfunction = \"round\"\nblock = 0\noccurrence = {occurrence}\n"
        )
    };
    vec![
        Case {
            name: "memory",
            program: "memory",
            config: PAGING.into(),
            snapshot: "function = \"booted\"\nblock = 0\njobs = 4\n",
            branches: round("early", 3)
                + &round("late", 27)
                + &round("twice", 5)
                + "[[snapshot.branch.inject]]\nfunction = \"round\"\nblock = 0\noccurrence = 9\n"
                + "[[snapshot.branch]]\nname = \"none\"\n",
            ends: ends(&[("early", Passes), ("late", Passes), ("twice", Passes), ("none", Passes)]),
            different: 4,
            flags: &["-Zmiri-permissive-provenance"],
        },
        Case {
            name: "smp-seeds",
            program: "smp",
            config: SMP.into(),
            snapshot: "function = \"booted\"\nblock = 0\njobs = 3\n",
            branches: (0..8)
                .map(|i| format!("[[snapshot.branch]]\nname = \"seed-{i}\"\nsmp_seed = {i}\n"))
                .collect(),
            ends: (0..8).map(|i| (format!("seed-{i}"), Any)).collect(),
            different: 4,
            ..Default::default()
        },
        Case {
            // The seeds of the interpreter: other compare-exchanges fail. Without
            // one, a branch goes on with the choices of the base run, also if it
            // has a seed for the next CPU.
            name: "seeds",
            program: "random",
            config: SMP.into(),
            snapshot: "function = \"booted\"\nblock = 0\njobs = 3\n",
            branches: (0..4)
                .map(|i| format!("[[snapshot.branch]]\nname = \"seed-{i}\"\nseed = {i}\n"))
                .chain((0..2).map(|i| {
                    format!("[[snapshot.branch]]\nname = \"smp-{i}\"\nsmp_seed = {i}\n")
                }))
                .collect(),
            ends: (0..4)
                .map(|i| (format!("seed-{i}"), Passes))
                .chain((0..2).map(|i| (format!("smp-{i}"), Passes)))
                .collect(),
            different: 5,
            ..Default::default()
        },
        Case {
            // The seeds of the random interrupts: they come at other times.
            name: "irq-seeds",
            program: "each_inject",
            config: format!("{RAM}[irq]\nrandom_injection_rate = 0.2\n"),
            snapshot: BOOTED,
            branches: (0..6)
                .map(|i| format!("[[snapshot.branch]]\nname = \"seed-{i}\"\nirq_seed = {i}\n"))
                .collect(),
            ends: (0..6).map(|i| (format!("seed-{i}"), Passes)).collect(),
            different: 3,
            ..Default::default()
        },
        Case {
            name: "each-inject-raise",
            program: "each_inject",
            config: RAM.to_owned() + &read_slot_injects(""),
            snapshot: "each_inject = true\n",
            ends: read_slot_ends(),
            different: 2,
            ..Default::default()
        },
        Case {
            name: "each-inject-hold",
            program: "each_inject",
            config: RAM.to_owned() + &read_slot_injects("mode = \"hold\"\nsource = \"ipi\""),
            snapshot: "each_inject = true\njobs = 4\n",
            ends: read_slot_ends(),
            different: 2,
            flags: &["-Zmiri-tree-borrows"],
            ..Default::default()
        },
        Case {
            // The interrupt arrives by itself before a point is reached.
            name: "each-inject-expires",
            program: "each_inject",
            config: RAM.to_owned()
                + &read_slot_injects("mode = \"hold\"\nsource = \"ipi\"\nmax_hold_steps = 1"),
            snapshot: "each_inject = true\n",
            ends: (0..11).map(|i| (format!("inject-{i}"), NotReached)).collect(),
            ..Default::default()
        },
        Case {
            // The base run goes on and writes to its memory while the branches run.
            name: "each-inject-memory",
            program: "memory",
            config: PAGING.to_owned()
                + &[("round", 3), ("round", 27), ("nowhere", 1)]
                    .map(|(function, occurrence)| {
                        format!("[[irq.inject]]\nfunction = \"{function}\"\nblock = 0\noccurrence = {occurrence}\n")
                    })
                    .concat(),
            snapshot: "each_inject = true\njobs = 2\n",
            ends: ends(&[("inject-0", Passes), ("inject-1", Passes), ("inject-2", NotReached)]),
            different: 2,
            flags: &["-Zmiri-permissive-provenance"],
            ..Default::default()
        },
        Case {
            name: "user-programs",
            program: "user",
            config: USER.into(),
            snapshot: "user = true\njobs = 2\n",
            branches: ["program_writes", "program_exits", "program_unknown_call"]
                .map(|name| {
                    format!("[[snapshot.branch]]\nname = \"{name}\"\nprogram = \"{name}\"\n")
                })
                .concat(),
            ends: ends(&[
                ("program_writes", Passes),
                ("program_exits", Passes),
                ("program_unknown_call", Error("unreachable")),
            ]),
            different: 1,
            ..Default::default()
        },
    ]
}

/// Runs the interpreter on `program` with the config `toml`, all in `dir`. Returns
/// the exit status and what it printed, both streams in order.
fn miri(dir: &Path, name: &str, program: &str, toml: &str, flags: &[&str]) -> (i32, String) {
    let config = dir.join(format!("{name}.toml"));
    fs::write(&config, toml).unwrap();
    let path = dir.join(format!("{name}.out"));
    let out = File::create(&path).unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_miri"))
        .arg(format!("tests/snapshot/{program}.rs"))
        .arg("--edition=2021")
        .arg(format!("--sysroot={}", env::var("MIRI_SYSROOT").expect("MIRI_SYSROOT must be set")))
        .arg(format!("-Zkmiri-toml={}", config.display()))
        .arg("--out-dir")
        .arg(dir)
        .args(flags)
        .env_remove("RUST_BACKTRACE")
        .stdout(out.try_clone().unwrap())
        .stderr(out)
        .status()
        .unwrap();
    (status.code().unwrap_or(-1), String::from_utf8_lossy(&fs::read(&path).unwrap()).into_owned())
}

/// `what` of a branch, `branch`, and of the run alone, `alone`: the latter is the
/// former after a beginning, with which `base`, of the base run, begins as well.
fn same(what: &str, base: &str, branch: &str, alone: &str) -> Result<(), String> {
    let Some(before) = alone.strip_suffix(branch) else {
        let at = alone.lines().rev().zip(branch.lines().rev()).take_while(|(a, b)| a == b).count();
        let line = |s: &str| s.lines().rev().nth(at).unwrap_or("(nothing)").to_owned();
        return Err(format!(
            "the {what} differs, {at} lines before the end:\n  branch: {}\n  alone:  {}",
            line(branch),
            line(alone)
        ));
    };
    if !base.starts_with(before) {
        return Err(format!("the {what} before the branch differs from that of the base run"));
    }
    Ok(())
}

/// The forked run of a case, and its branches alone.
fn run_case(case: &Case, dir: &Path) -> Result<(), String> {
    let snapshot = |more: &str| {
        format!("{}[snapshot]\nsteps = 1\n{}{more}{}", case.config, case.snapshot, case.branches)
    };
    let run = |name: &str, toml: String| miri(dir, name, case.program, &toml, case.flags);
    // The lines about the branches themselves are not of the program.
    let own = Regex::new("(?m)^KMiri snapshot: .*\n").unwrap();
    let program_output = |out: &str| own.replace_all(out, "").into_owned();
    let held =
        Regex::new(r"(?m)^KMiri IRQ: action=hold-(?:started|expired) inject=(\d+) .*\n").unwrap();
    let read = |path: PathBuf| {
        fs::read_to_string(&path).map_err(|err| format!("cannot read `{}`: {err}", path.display()))
    };

    let (base_exit, base_out) = run("forked", snapshot("dir = \"forked\"\n"));
    let context = |err: String| format!("{err}\n--- the base run printed\n{base_out}");
    let forked = dir.join("forked");
    let results = read(forked.join("results.tsv")).map_err(context)?;
    let base_steps = read(forked.join("base.steps")).map_err(context)?;
    let mut memories = BTreeSet::new();
    let mut failed = false;
    for (i, (branch, end)) in case.ends.iter().enumerate() {
        let err = |err: String| Err(context(format!("branch {branch}: {err}")));
        let line = results.lines().find(|line| line.split('\t').next() == Some(branch));
        if *end == NotReached {
            let told = format!("branch={branch} action=not-reached");
            if line.is_some() || !base_out.contains(&told) {
                return err("it should not be reached".into());
            }
            continue;
        }
        let Some(exit) = line.and_then(|line| line.split('\t').nth(1)) else {
            return err(format!("not in the results:\n{results}"));
        };
        let log = read(forked.join(format!("{branch}.log")))?;
        failed |= exit != "0";
        match end {
            Passes if exit != "0" => return err(format!("exit status {exit}\n{log}")),
            Error(message) if exit != "1" || !log.contains(message) => {
                return err(format!("exit status {exit}, expected the error `{message}`\n{log}"));
            }
            _ => {}
        }

        let dir_alone = format!("alone-{branch}");
        let only = format!("dir = \"{dir_alone}\"\nonly = \"{branch}\"\n");
        let (alone_exit, alone_out) = run(&dir_alone, snapshot(&only));
        if alone_exit.to_string() != exit {
            return err(format!("exit status {exit}, alone {alone_exit}\n{alone_out}"));
        }
        let steps = read(forked.join(format!("{branch}.steps")))?;
        let alone_steps = read(dir.join(&dir_alone).join(format!("{branch}.steps")))?;
        if steps.lines().count() < 5 || steps.len() == alone_steps.len() {
            return err(format!("nothing to compare:\n{steps}"));
        }
        memories.insert(steps.lines().last().unwrap().to_owned());
        let alone_out = program_output(&alone_out);
        // The base run holds the interrupt back for each entry, and says so.
        let base_out_here = held
            .replace_all(&program_output(&base_out), |c: &Captures<'_>| {
                if branch.strip_prefix("inject-") == Some(&c[1]) {
                    c[0].to_owned()
                } else {
                    String::new()
                }
            })
            .into_owned();
        if let Err(e) = same("steps", &base_steps, &steps, &alone_steps)
            .and_then(|()| same("output", &base_out_here, &log, &alone_out))
        {
            return err(e);
        }

        // And as without any `[snapshot]`.
        if case.snapshot.contains("each_inject") {
            let mut entries = case.config.split("[[irq.inject]]");
            let config = entries.next().unwrap().to_owned();
            let entry = entries.nth(i).unwrap();
            let (exit_single, out) =
                run(&format!("single-{branch}"), format!("{config}[[irq.inject]]{entry}"));
            let alone = alone_out.replace(&format!(" inject={i} "), " inject=0 ");
            if (exit_single, &out) != (alone_exit, &alone) {
                return err(format!(
                    "with only this entry: exit status {exit_single}\n{out}--- not {alone_exit}\n{alone}"
                ));
            }
        }
    }
    // The base run is as a run without any interrupt of the entries, to its end.
    if case.ends.last().unwrap().1 == NotReached {
        let entries: Vec<_> = case.config.split("[[irq.inject]]").collect();
        let toml = format!(
            "{}[[irq.inject]]{}[snapshot]\nsteps = 1\ndir = \"quiet\"\neach_inject = true\n",
            entries[0],
            entries.last().unwrap()
        );
        let (exit, out) = run("quiet", toml);
        let steps = read(dir.join("quiet/base.steps"))?;
        let quiet = |out: &str| held.replace_all(&program_output(out), "").into_owned();
        if exit != 0 || steps != base_steps || quiet(&out) != quiet(&base_out) {
            return Err(context(format!("not as without interrupts: exit status {exit}\n{out}")));
        }
    }
    if base_exit != i32::from(failed) {
        return Err(context(format!("exit status {base_exit} of the base run")));
    }
    // The base run itself ends well in all cases, whatever its branches do.
    if !results.lines().last().unwrap().starts_with("base\t0\t") {
        return Err(context(format!("the last line is not that of the base run:\n{results}")));
    }
    if case.ends.iter().any(|(_, end)| *end == Any)
        && (!failed || !results.lines().any(|l| l.starts_with("seed-") && l.contains("\t0\t")))
    {
        return Err(context(format!("some branches end well and some do not:\n{results}")));
    }
    if memories.len() < case.different {
        return Err(format!("only {} of the branches differ", memories.len()));
    }
    Ok(())
}

/// A branch that does not end is ended, and does not hold up the others.
fn timeout(dir: &Path) -> Result<(), String> {
    let toml = format!(
        "{USER}[snapshot]\nuser = true\ndir = \"out\"\ntimeout_secs = 20\njobs = 2\n{}",
        ["program_never_ends", "program_exits"]
            .map(|name| format!("[[snapshot.branch]]\nname = \"{name}\"\nprogram = \"{name}\"\n"))
            .concat()
    );
    let (exit, out) = miri(dir, "timeout", "user", &toml, &[]);
    let results = fs::read_to_string(dir.join("out/results.tsv")).unwrap_or_default();
    let ended = |line: &str| results.lines().any(|l| l.starts_with(line));
    if exit != 1 || !ended("program_never_ends\ttimeout\t") || !ended("program_exits\t0\t") {
        return Err(format!("exit status {exit}\n{results}\n{out}"));
    }
    Ok(())
}

/// Neither the base run nor a branch leaves the incremental cache of the
/// compiler in a state that a later run trips over.
fn incremental(dir: &Path) -> Result<(), String> {
    let cache = format!("-Cincremental={}", dir.join("cache").display());
    let plain = format!("{RAM}{}", read_slot_injects(""));
    let toml = format!("{plain}[snapshot]\neach_inject = true\ndir = \"out\"\njobs = 4\n");
    let mut seen = Vec::new();
    for (name, toml) in [("first", &toml), ("plain", &plain), ("second", &toml), ("third", &toml)] {
        let (exit, out) = miri(dir, name, "each_inject", toml, &[&cache]);
        if exit != 1 || out.contains("incremental") || out.contains("internal compiler error") {
            return Err(format!("{name}: exit status {exit}\n{out}"));
        }
        if name != "plain" {
            let log = |i| fs::read_to_string(dir.join(format!("out/inject-{i}.log"))).unwrap();
            seen.push((0..10).map(log).collect::<Vec<_>>());
        }
    }
    if seen.iter().any(|logs| *logs != seen[0]) {
        return Err(format!("the output differs between the runs: {seen:#?}"));
    }
    Ok(())
}

/// A branch that cannot start ends the run with an error, and nothing says that
/// it, or one after it, is not reached. Those before it end as they do.
fn cannot_start(dir: &Path) -> Result<(), String> {
    // In the way of its output.
    fs::create_dir_all(dir.join("out/inject-3.log")).unwrap();
    let toml =
        format!("{RAM}{}[snapshot]\neach_inject = true\ndir = \"out\"\n", read_slot_injects(""));
    let (exit, out) = miri(dir, "cannot-start", "each_inject", &toml, &[]);
    let results = fs::read_to_string(dir.join("out/results.tsv")).unwrap_or_default();
    let ended: Vec<_> = results.lines().skip(1).filter_map(|l| l.split('\t').next()).collect();
    if exit != 1
        || !out.contains("cannot start the branch `inject-3`")
        || out.contains("not-reached")
        || ended.last() != Some(&"base")
        || !results.contains("base\t1\t")
        || !results.contains("inject-2\t0\t")
        || results.contains("inject-3")
    {
        return Err(format!("exit status {exit}\n{results}\n{out}"));
    }
    Ok(())
}

/// What a snapshot cannot be combined with is an error before the program
/// starts, and so is a config that makes no sense.
fn refused(dir: &Path) -> Result<(), String> {
    let seed = "[[snapshot.branch]]\nname = \"a\"\n";
    let with = |point: &str, more: &str| format!("{RAM}[snapshot]\n{point}{seed}{more}");
    let each = |entries: &str| format!("{RAM}{entries}[snapshot]\neach_inject = true\n");
    let entry = |more: &str| format!("[[irq.inject]]\nfunction = \"f\"\nblock = 0\n{more}\n");
    let user = |point: &str, program: &str| {
        format!("{USER}[snapshot]\nuser = true\n{point}{seed}program = \"{program}\"\n")
    };
    let hold = "mode = \"hold\"\nsource = \"ipi\"";
    let good = with(BOOTED, "");
    let gpu = "[[virtio_gpu]]\nbase_addr = 0x10001000\nirq = 5\nscreendump = \"s.ppm\"\n";
    let runs: &[(&str, String, &[&str], &str)] = &[
        ("many-seeds", good.clone(), &["-Zmiri-many-seeds=0..2"], "-Zmiri-many-seeds"),
        ("threads", good.clone(), &["-Zthreads=2"], "more than one thread"),
        ("host", good.clone(), &["-Zmiri-disable-isolation"], "-Zmiri-disable-isolation"),
        ("native", good.clone(), &["-Zmiri-native-lib=Cargo.toml"], "-Zmiri-native-lib"),
        ("profile", good.clone(), &["-Zmiri-measureme=p"], "-Zmiri-measureme"),
        ("screendump", with(BOOTED, gpu), &[], "screendump"),
        ("no-point", with("", ""), &[], "the point is either"),
        ("two-points", with(&format!("{BOOTED}user = true\n"), ""), &[], "the point is either"),
        ("no-block", with("function = \"f\"\n", ""), &[], "needs `function` and `block`"),
        ("no-branch", format!("{RAM}[snapshot]\n{BOOTED}"), &[], "no `[[snapshot.branch]]`"),
        ("same-name", with(BOOTED, seed), &[], "two branches are called `a`"),
        ("path-name", with(BOOTED, "[[snapshot.branch]]\nname = \"../b\"\n"), &[], "is made of"),
        ("base-name", with(BOOTED, "[[snapshot.branch]]\nname = \"base\"\n"), &[], "is not `base`"),
        ("no-only", with(&format!("{BOOTED}only = \"b\"\n"), ""), &[], "no branch is called `b`"),
        ("steps", with(&format!("{BOOTED}steps = 1\n"), ""), &[], "`steps` needs a `dir`"),
        ("one-cpu", with(BOOTED, "smp_seed = 1\n"), &[], "changes nothing with one CPU"),
        ("no-random", with(BOOTED, "irq_seed = 1\n"), &[], "without `[irq] random_injection_rate`"),
        (
            "bad-inject",
            with(
                BOOTED,
                "[[snapshot.branch.inject]]\nfunction = \"f\"\nblock = 0\noccurrence = 0\n",
            ),
            &[],
            "occurrence",
        ),
        (
            "no-device",
            with(BOOTED, "[[snapshot.branch.inject]]\nfunction = \"f\"\nblock = 0\nsource = 5\n"),
            &[],
            "an interrupt that no device raised cannot arrive",
        ),
        ("no-inject", each(""), &[], "`each_inject` needs"),
        ("two-modes", each(&(entry("") + &entry(hold))), &[], "have one `mode`"),
        (
            "missed",
            with("function = \"nowhere\"\nblock = 0\n", ""),
            &[],
            "ended before it reached the point",
        ),
        (
            // At the second return to user mode another program runs already.
            "late-program",
            user("occurrence = 2\n", "program_exits"),
            &[],
            "never started the `program`",
        ),
        (
            "no-dir",
            with(&format!("{BOOTED}dir = \"no-dir.toml/out\"\n"), ""),
            &[],
            "cannot write to",
        ),
        ("no-program", user("", "none"), &[], "0 of the programs"),
    ];
    let mut wrong = String::new();
    thread::scope(|scope| {
        let started: Vec<_> = runs
            .iter()
            .map(|(name, toml, flags, message)| {
                let program = if name.ends_with("-program") { "user" } else { "each_inject" };
                let toml = toml.clone();
                (name, message, scope.spawn(move || miri(dir, name, program, &toml, flags)))
            })
            .collect();
        for (name, message, run) in started {
            let (exit, out) = run.join().unwrap();
            let started = out.contains("value=") && !matches!(*name, "missed" | "late-program");
            if exit == 0 || started || !out.contains(message) {
                wrong += &format!("{name}: exit status {exit}, expected `{message}`\n{out}\n");
            }
        }
    });
    if wrong.is_empty() { Ok(()) } else { Err(wrong) }
}

type Test = (String, Box<dyn Fn(&Path) -> Result<(), String> + Send + Sync>);

fn main() -> ExitCode {
    // As the UI tests: arguments that are no options say what a test's name
    // contains, `--skip` what it does not.
    let mut filters = Vec::new();
    let mut skip = Vec::new();
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--skip" {
            skip.extend(args.next());
        } else if !arg.starts_with('-') {
            filters.push(arg);
        }
    }
    // `./miri test --target`: `MIRI_SYSROOT` is for that target.
    if !cfg!(target_os = "linux") || env::var_os("MIRI_TEST_TARGET").is_some() {
        println!("snapshot: runs on a Linux host, for the host");
        return ExitCode::SUCCESS;
    }
    let mut tests: Vec<Test> = Vec::new();
    for case in cases() {
        tests.push((case.name.into(), Box::new(move |dir| run_case(&case, dir))));
    }
    tests.push(("timeout".into(), Box::new(timeout)));
    tests.push(("incremental".into(), Box::new(incremental)));
    tests.push(("cannot-start".into(), Box::new(cannot_start)));
    tests.push(("refused".into(), Box::new(refused)));
    let tests =
        tests.into_iter().map(|(name, test)| (format!("tests/kmiri/snapshot/{name}"), test));
    let tests: Vec<Test> = tests
        .filter(|(name, _)| filters.is_empty() || filters.iter().any(|f| name.contains(f)))
        .filter(|(name, _)| !skip.iter().any(|s| name.contains(s)))
        .collect();

    let tmp = tempfile::Builder::new().prefix("kmiri-snapshot-").tempdir().unwrap();
    let mut failed = 0;
    thread::scope(|scope| {
        let running: Vec<_> = tests
            .iter()
            .enumerate()
            .map(|(i, (name, test))| {
                let dir = tmp.path().join(i.to_string());
                fs::create_dir(&dir).unwrap();
                (name, scope.spawn(move || test(&dir)))
            })
            .collect();
        for (name, running) in running {
            match running.join().unwrap_or_else(|_| Err("the test panicked".into())) {
                Ok(()) => println!("{name} ... ok"),
                Err(err) => {
                    failed += 1;
                    println!("{name} ... FAILED\n{err}\nFAILED TEST: {name}");
                }
            }
        }
    });
    println!("\nsnapshot: {} passed, {failed} failed", tests.len() - failed);
    if failed == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
