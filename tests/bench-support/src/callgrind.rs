//! How the cost of each path grows with its input. [`main`] and [`main_phased`] fail when a path costs more than
//! `n^MAX_EXPONENT`. So a quadratic path shows on the run that adds it.
//!
//! The cost is the count of instructions that the callgrind of Valgrind sees. A bench calls
//! [`fixed_seed`](crate::fixed_seed), so the same code costs the same on every run: there is no noise and no retry. Only
//! an HTTP path still moves, by about 4000 instructions, when a new second changes the `Date` header.
//!
//! Each path runs at each size in a process of its own. The runs go side by side, one per core, the smallest sizes
//! first. Only the call of its work is counted and not the building of its input. A [`Phased`] path counts each phase
//! apart in that one run: callgrind writes a count each time a phase ends. The steepest step between two sizes counts.
//! So fixed costs at the small sizes cannot hide growth at the large ones. Needs `valgrind` on the path (Linux).
//!
//! With `--judge-change` a path also fails when its largest size costs over 3% more than what `main` counted. `main`
//! also keeps the cost of each function there, so a row that fails prints the functions that rose most.

use std::hash::{BuildHasher, RandomState};
use std::process::{Command, ExitCode};

use crate::functions::{self, Report};
use crate::results::{self, Results};
use crate::table::{Column, Table};
use crate::to_f64;
use crate::{Path, Phased, Work};

/// The largest `k` in `cost ~ n^k` that a path may show. n log n fits under it. n^1.5 and n^2 do not.
const MAX_EXPONENT: f64 = 1.3;
/// A step this steep stops a path before its larger sizes. It is quadratic apart from fixed costs.
const STOP_EXPONENT: f64 = 1.8;
/// The most percent that a path may cost over `main`.
const MAX_CHANGE: f64 = 3.0;
/// The argument that fails a path over [`MAX_CHANGE`].
const JUDGE_CHANGE: &str = "--judge-change";
/// The name that callgrind gives the function each phase runs in (`crate::path`).
const PHASE_FN: &str = "bench_support::path::measured_phase";
/// How many lines of the stderr of a failed run an error quotes: the last ones, where the panic is.
const ERROR_LINES: usize = 5;
/// The argument that runs one path at one size in the process that callgrind watches.
const MEASURE: &str = "--measure";

/// Defines the `getrandom` of the C library in a bench, so that hash maps have the same seeds on every run.
///
/// With random seeds the count of the same code moves by up to 7%. Only the bench that calls it has fixed seeds: another
/// binary that links this crate keeps random ones.
#[macro_export]
macro_rules! fixed_seed {
    () => {
        #[expect(unsafe_code, reason = "replaces a function of the C library, which std calls for the seed")]
        #[unsafe(no_mangle)]
        unsafe extern "C" fn getrandom(buffer: *mut u8, length: usize, _flags: u32) -> isize {
            // SAFETY: the caller passes a buffer of `length` writable bytes.
            unsafe { buffer.write_bytes(1, length) };
            length.cast_signed()
        }
    };
}

/// Does a hash map start from the same seed in each thread? Each thread asks for its own.
///
/// Never called in the process that callgrind counts: once a process has started a thread, `malloc` locks and costs more.
fn has_fixed_seed() -> bool {
    let hash = || std::thread::spawn(|| RandomState::new().hash_one(0)).join().ok();
    hash() == hash()
}

/// A path as [`check`] counts it: [`Path`] is one phase without a name, [`Phased`] has its own.
struct Target {
    name: &'static str,
    /// Empty for a [`Path`]: its whole work is one count.
    phases: &'static [&'static str],
    prepare: fn(usize) -> (usize, Work),
}

/// Checks every path at every size. When callgrind runs it with `--measure` it runs one path at one size. Names on the
/// command line (`cargo bench --bench scaling -- text_encode`) check only those paths.
///
/// `bench` labels its results, to compare with what `main` measured ([`Results`]).
pub fn main(bench: &str, paths: &[Path], sizes: &[usize]) -> ExitCode {
    let targets: Vec<Target> = paths.iter().map(|p| Target { name: p.name, phases: &[], prepare: p.prepare }).collect();
    run(bench, &targets, sizes)
}

/// [`main`] for paths whose phases are counted apart. Its table has a row per phase.
pub fn main_phased(bench: &str, paths: &[Phased], sizes: &[usize]) -> ExitCode {
    let targets: Vec<Target> =
        paths.iter().map(|p| Target { name: p.name, phases: p.phases, prepare: p.prepare }).collect();
    run(bench, &targets, sizes)
}

fn run(bench: &str, targets: &[Target], sizes: &[usize]) -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [_, MEASURE, name, size] => measure(targets, name, size),
        [program, ref rest @ ..] => {
            let names: Vec<&str> = rest.iter().copied().filter(|a| !a.starts_with('-')).collect();
            let picked: Vec<&Target> = targets.iter().filter(|t| names.is_empty() || names.contains(&t.name)).collect();
            check(bench, &picked, sizes, program, rest.contains(&JUDGE_CHANGE))
        }
        [] => ExitCode::FAILURE,
    }
}

/// Runs `name` once at `size`. Only [`measured`] is counted, or each phase of a phased path.
fn measure(targets: &[Target], name: &str, size: &str) -> ExitCode {
    let (Some(target), Ok(size)) = (targets.iter().find(|t| t.name == name), size.parse()) else {
        return ExitCode::FAILURE;
    };
    let (_, mut work) = (target.prepare)(size);
    if target.phases.is_empty() {
        measured(&mut work);
    } else {
        work();
    }
    ExitCode::SUCCESS
}

/// The call callgrind counts: `--toggle-collect` selects it.
#[inline(never)]
fn measured(work: &mut Work) {
    work();
}

/// How the cost of a phase grew. That is the steepest step between two sizes and whether a step was so steep that the
/// larger sizes were left out.
#[derive(Clone, Copy)]
struct Growth {
    steepest: f64,
    stopped: bool,
    /// The instructions at the largest size that ran.
    last: f64,
}

/// Counts every path at every size, prints how each phase grew and fails if one grew faster than [`MAX_EXPONENT`] or,
/// with `judge_change`, costs over [`MAX_CHANGE`] percent more than on `main`.
///
/// # Panics
/// The bench does not call [`fixed_seed`](crate::fixed_seed), or runs on another system than Linux.
fn check(bench: &str, targets: &[&Target], sizes: &[usize], program: &str, judge_change: bool) -> ExitCode {
    assert!(
        has_fixed_seed(),
        "call `bench_support::fixed_seed!()` in the bench and run it on Linux, or its counts move"
    );
    let mut results = Results::open(bench);
    let mut failed = false;
    // In the order of their names, so a path is easy to find in the table. Its phases stay in the order they run.
    let mut targets = targets.to_vec();
    targets.sort_by_key(|t| t.name);
    let phased = targets.iter().any(|t| !t.phases.is_empty());

    let mut columns = vec![Column::left("bench", targets.iter().map(|t| t.name.len()).max().unwrap_or_default())];
    if phased {
        let widest = targets.iter().flat_map(|t| t.phases).map(|p| p.len()).max().unwrap_or_default();
        columns.push(Column::left("phase", widest));
    }
    columns.extend([
        Column::right("n^k", &format!("{MAX_EXPONENT:.2}")),
        Column::right("max", &format!("{MAX_EXPONENT:.2}")),
        Column::right("head_Minstr", "99999.9"),
        Column::right("main_Minstr", "99999.9"),
        Column::right("change_%", "+999.9"),
        Column::right("max_%", "+9.9"),
        Column::left("result", "stopped".len()),
    ]);
    // Counted first: the header and the rows then print together, however long the runs last.
    let runs = counted(&targets, sizes, program);
    let table = Table::new(&columns);
    let mut functions = vec![];
    let mut risen = vec![];
    for (target, runs) in targets.iter().zip(&runs) {
        functions.extend(steep_functions(target, sizes, runs).into_iter().map(|s| (target.name, s)));
        let growths = match growth(target, sizes, runs) {
            Ok(growths) => growths,
            Err(why) => {
                std::io::Write::flush(&mut std::io::stdout()).ok();
                eprintln!("{why}");
                return ExitCode::FAILURE;
            }
        };
        let names: Vec<&str> = if target.phases.is_empty() { vec![""] } else { target.phases.to_vec() };
        let largest = runs.last().and_then(|run| run.as_ref()?.as_ref().ok());
        for (i, (phase, growth)) in names.iter().zip(growths).enumerate() {
            let (row, over) = phase_row((target.name, phase), phased, growth, &mut results, judge_change);
            table.row(&row);
            failed |= over;
            let Some(report) = largest.and_then(|reports| reports.get(i)) else { continue };
            let key = |function: &str| format!("{} {function}", phase_key(target.name, phase));
            if over {
                risen.push((
                    phase_key(target.name, phase),
                    functions::risen(report, |function| results.main(&key(function))),
                ));
            }
            for (function, count) in functions::kept(report) {
                results.record(&key(function), count);
            }
        }
    }
    results.save();
    print_functions(&targets, &functions);
    print_risen(&risen);
    if failed || !functions.is_empty() {
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// The key of a phase in [`Results`].
fn phase_key(name: &str, phase: &str) -> String {
    if phase.is_empty() { name.to_owned() } else { format!("{name}/{phase}") }
}

/// The row of one phase of a path, and whether it fails: it grew faster than [`MAX_EXPONENT`] or, with `judge_change`,
/// costs over [`MAX_CHANGE`] percent more than on `main`. Its instructions at the largest size stand beside those that
/// `main` counted, and are kept for the next run on `main`.
fn phase_row(
    (name, phase): (&str, &str),
    phased: bool,
    growth: Growth,
    results: &mut Results,
    judge_change: bool,
) -> (Vec<String>, bool) {
    let key = phase_key(name, phase);
    let millions = growth.last / MILLION;
    let main = results.main(&key);
    let costlier = judge_change && main.is_some_and(|m| millions > m * (1.0 + MAX_CHANGE / 100.0));
    let over = growth.steepest > MAX_EXPONENT || costlier;
    // A path stops only on a step steeper than the limit: it fails, and its larger sizes did not run.
    let result = match (over, growth.stopped) {
        (_, true) => "stopped",
        (true, false) => "FAIL",
        (false, false) => "ok",
    };
    if !growth.stopped {
        results.record(&key, millions);
    }
    let mut row = vec![name.to_owned()];
    if phased {
        row.push(phase.to_owned());
    }
    row.extend([
        format!("{:.2}", growth.steepest),
        format!("{MAX_EXPONENT:.2}"),
        format!("{millions:.1}"),
        results::shown(main, 1),
        results::change(millions, main),
        if judge_change { format!("{MAX_CHANGE:+.1}") } else { "-".to_owned() },
        result.to_owned(),
    ]);
    (row, over)
}

/// Instructions are shown in millions.
const MILLION: f64 = 1_000_000.0;

/// The functions of `target` whose own cost grew faster than [`MAX_EXPONENT`], over the sizes that it ran at.
fn steep_functions(target: &Target, sizes: &[usize], runs: &[Counts]) -> Vec<functions::Steep> {
    let mut bytes = vec![];
    let mut reports = vec![];
    for (&size, run) in sizes.iter().zip(runs) {
        let Some(Ok(r)) = run else { break };
        bytes.push(to_f64(u64::try_from((target.prepare)(size).0).unwrap_or(u64::MAX)));
        reports.push(r.clone());
    }
    functions::steep(&bytes, &reports, MAX_EXPONENT)
}

/// The longest function name a row shows: a generic Rust path can run to hundreds of characters.
const FUNCTION_WIDTH: usize = 90;

/// Returns the start of a function name, at most [`FUNCTION_WIDTH`] characters.
fn cut(function: &str) -> String {
    function.chars().take(FUNCTION_WIDTH).collect()
}

/// Prints the functions that rose most against `main` in each row that failed.
fn print_risen(rows: &[(String, Vec<functions::Risen>)]) {
    let all = || rows.iter().flat_map(|(key, risen)| risen.iter().map(move |f| (key, f)));
    if all().next().is_none() {
        return;
    }
    println!();
    let table = Table::new(&[
        Column::left("bench", all().map(|(key, _)| key.len()).max().unwrap_or_default()),
        Column::left("risen function", all().map(|(_, f)| cut(&f.function).chars().count()).max().unwrap_or_default()),
        Column::right("head_Minstr", "99999.99"),
        Column::right("main_Minstr", "99999.99"),
        Column::right("change_%", "+999.9"),
    ]);
    for (key, f) in all() {
        table.row(&[
            key.clone(),
            cut(&f.function),
            format!("{:.2}", f.now / MILLION),
            results::shown(f.main.map(|m| m / MILLION), 2),
            results::change(f.now, f.main),
        ]);
    }
}

/// Prints the functions whose own cost grew faster than the limit, if any: their bench, their phase when the bench has
/// phases, their name, growth and share of their phase at the largest size.
fn print_functions(targets: &[&Target], steep: &[(&str, functions::Steep)]) {
    if steep.is_empty() {
        return;
    }
    let phase_name = |name: &str, i: usize| {
        targets.iter().find(|t| t.name == name).and_then(|t| t.phases.get(i)).copied().unwrap_or("")
    };
    let phased = steep.iter().any(|(n, s)| !phase_name(n, s.phase).is_empty());
    println!();
    let mut columns = vec![Column::left("bench", steep.iter().map(|(n, _)| n.len()).max().unwrap_or_default())];
    if phased {
        columns.push(Column::left(
            "phase",
            steep.iter().map(|(n, s)| phase_name(n, s.phase).len()).max().unwrap_or_default(),
        ));
    }
    columns.extend([
        Column::left("function", steep.iter().map(|(_, s)| cut(&s.function).chars().count()).max().unwrap_or_default()),
        Column::right("n^k", "9.99"),
        Column::right("max", &format!("{MAX_EXPONENT:.2}")),
        Column::right("share", "100.0%"),
        Column::left("result", "FAIL".len()),
    ]);
    let table = Table::new(&columns);
    for (name, s) in steep {
        let mut row = vec![(*name).to_owned()];
        if phased {
            row.push(phase_name(name, s.phase).to_owned());
        }
        row.extend([
            cut(&s.function),
            format!("{:.2}", s.exponent),
            format!("{MAX_EXPONENT:.2}"),
            format!("{:.1}%", s.share * 100.0),
            "FAIL".to_owned(),
        ]);
        table.row(&row);
    }
}

/// What one run counted: one report, or one per phase. `None` for a run that a steep step skipped.
type Counts = Option<Result<Vec<Report>, String>>;

/// [`growth`] of every target. Each core starts the next run (a target at a size) as soon as it is free, the sizes of a
/// target side by side. The smallest sizes go first: a target's largest run starts last, and is skipped when a step
/// that already finished is steeper than [`STOP_EXPONENT`].
fn counted(targets: &[&Target], sizes: &[usize], program: &str) -> Vec<Vec<Counts>> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Mutex, PoisonError};
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let runs: Vec<(usize, usize)> = (0..sizes.len()).flat_map(|s| (0..targets.len()).map(move |t| (t, s))).collect();
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<Vec<Counts>>> = Mutex::new(vec![vec![None; sizes.len()]; targets.len()]);
    std::thread::scope(|scope| {
        for _ in 0..cores.min(runs.len()) {
            scope.spawn(|| {
                while let Some(&(t, s)) = runs.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let steep = {
                        let d = done.lock().unwrap_or_else(PoisonError::into_inner);
                        growth(targets[t], sizes, &d[t]).is_ok_and(|g| g.iter().any(|g| g.steepest > STOP_EXPONENT))
                    };
                    if !steep {
                        let counts = instructions(program, targets[t], sizes[s]);
                        done.lock().unwrap_or_else(PoisonError::into_inner)[t][s] = Some(counts);
                    }
                }
            });
        }
    });
    done.into_inner().unwrap_or_else(PoisonError::into_inner)
}

/// How `target` grew over the runs that counted it, in the order of `sizes`, each phase apart. A run that did not
/// count (skipped, or not yet done) ends it: the target is marked stopped.
fn growth(target: &Target, sizes: &[usize], runs: &[Counts]) -> Result<Vec<Growth>, String> {
    let mut growths = vec![Growth { steepest: 0.0, stopped: false, last: 0.0 }; target.phases.len().max(1)];
    let mut before: Option<(f64, Vec<f64>)> = None;
    for (&size, run) in sizes.iter().zip(runs) {
        let Some(counts) = run else {
            for g in &mut growths {
                g.stopped = true;
            }
            break;
        };
        let counts: Vec<f64> = counts.clone()?.iter().map(|r| to_f64(r.total)).collect();
        let (bytes, _) = (target.prepare)(size);
        let bytes = to_f64(u64::try_from(bytes).map_err(|e| e.to_string())?);
        if let Some((x0, ref y0)) = before {
            for (g, (y0, y1)) in growths.iter_mut().zip(y0.iter().zip(&counts)) {
                g.steepest = g.steepest.max(exponent((x0, *y0), (bytes, *y1)));
            }
        }
        for (g, c) in growths.iter_mut().zip(&counts) {
            g.last = *c;
        }
        before = Some((bytes, counts));
    }
    Ok(growths)
}

/// The instructions that `target` costs at `size` as callgrind counts them in a run of this program: one count, or
/// one per phase in the order they ran. The error says which step failed.
#[expect(clippy::disallowed_methods, reason = "runs the bench under valgrind and parses its report")]
#[expect(clippy::needless_collect, reason = "the reports are parsed before they are removed")]
fn instructions(program: &str, target: &Target, size: usize) -> Result<Vec<Report>, String> {
    let out = std::env::temp_dir().join(format!("callgrind-{}-{size}-{}", target.name, std::process::id()));
    let mut valgrind = Command::new("valgrind");
    valgrind.args(["--tool=callgrind", "--collect-atstart=no"]);
    // A thread counts apart from the one that started it: the generator runs the work of each thread it starts in a
    // call of `on_own_thread`, which the main thread never makes.
    valgrind.arg("--toggle-collect=*on_own_thread*");
    if target.phases.is_empty() {
        valgrind.arg("--toggle-collect=*measured*");
    } else {
        // Each phase is a call of `measured_phase`: its count is written as it ends, to `<out>.1`, `<out>.2` and on.
        // `--dump-after` expects the exact name that callgrind gives the function, and no pattern.
        valgrind.args([format!("--toggle-collect={PHASE_FN}"), format!("--dump-after={PHASE_FN}")]);
    }
    let run = valgrind
        .arg(format!("--callgrind-out-file={}", out.display()))
        .args([program, MEASURE, target.name, &size.to_string()])
        .output()
        .map_err(|e| format!("valgrind did not start ({e}): install valgrind"))?;
    let reports: Vec<std::path::PathBuf> = if target.phases.is_empty() {
        vec![out.clone()]
    } else {
        (1..=target.phases.len()).map(|i| std::path::PathBuf::from(format!("{}.{i}", out.display()))).collect()
    };
    let counts: Vec<Option<Report>> = reports.iter().map(|r| functions::read(r)).collect();
    std::fs::remove_file(&out).ok();
    for r in &reports {
        std::fs::remove_file(r).ok();
    }
    if !run.status.success() {
        let stderr = String::from_utf8_lossy(&run.stderr);
        let last: Vec<&str> = stderr.lines().rev().take(ERROR_LINES).collect();
        return Err(format!("{} at {size}: the run failed ({}): {}", target.name, run.status, last.join(" | ")));
    }
    counts
        .into_iter()
        .enumerate()
        .map(|(i, c)| {
            c.ok_or_else(|| match target.phases.get(i) {
                Some(phase) => format!("{} at {size}: callgrind wrote no count for phase `{phase}`", target.name),
                None => format!("{} at {size}: callgrind wrote no count", target.name),
            })
        })
        .collect()
}

/// `k` in `y ~ x^k` between two points.
fn exponent((x0, y0): (f64, f64), (x1, y1): (f64, f64)) -> f64 {
    (y1 / y0).log(x1 / x0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A target whose input is `size` bytes and whose work does nothing.
    const TARGET: Target = Target { name: "t", phases: &[], prepare: |size| (size, Box::new(|| ())) };

    /// One run that counted `total` instructions.
    fn ran(total: u64) -> Vec<Report> {
        vec![Report { total, functions: std::collections::BTreeMap::new() }]
    }

    #[test]
    fn the_exponent_of_linear_and_quadratic_growth() {
        assert!((exponent((10.0, 50.0), (100.0, 500.0)) - 1.0).abs() < 1e-9);
        assert!((exponent((10.0, 50.0), (100.0, 5000.0)) - 2.0).abs() < 1e-9);
    }

    /// The steepest step counts, not the average: linear, then quadratic.
    #[test]
    fn growth_keeps_the_steepest_step() {
        let [g] = growth(&TARGET, &[10, 100, 1000], &[Some(Ok(ran(10))), Some(Ok(ran(100))), Some(Ok(ran(10_000)))])
            .unwrap()[..]
        else {
            panic!("one phase")
        };
        assert!((g.steepest - 2.0).abs() < 1e-9 && !g.stopped && (g.last - 10_000.0).abs() < 1e-9);
    }

    /// A run that did not count stops the target: no step after it is guessed.
    #[test]
    fn a_missing_run_stops_the_target() {
        let [g] = growth(&TARGET, &[10, 100, 1000], &[Some(Ok(ran(10))), None, Some(Ok(ran(1_000_000)))]).unwrap()[..]
        else {
            panic!("one phase")
        };
        assert!(g.stopped && g.steepest.abs() < 1e-9 && (g.last - 10.0).abs() < 1e-9);
    }

    /// A path that costs over [`MAX_CHANGE`] percent more than on `main` fails, only when changes are judged.
    #[test]
    fn a_path_costlier_than_on_main_fails() {
        let mut results = Results::with_main([("t".to_owned(), 100.0)]);
        let mut fails = |millions: f64, judge_change| {
            let growth = Growth { steepest: 1.0, stopped: false, last: millions * MILLION };
            phase_row(("t", ""), false, growth, &mut results, judge_change).1
        };
        assert!(fails(103.1, true));
        assert!(!fails(102.9, true));
        assert!(!fails(103.1, false));
    }

    /// A path that `main` did not count passes.
    #[test]
    fn a_path_new_to_main_passes() {
        let growth = Growth { steepest: 1.0, stopped: false, last: MILLION };
        assert!(!phase_row(("t", ""), false, growth, &mut Results::with_main([]), true).1);
    }

    /// A failed run is an error and no growth.
    #[test]
    fn a_failed_run_is_an_error() {
        assert!(growth(&TARGET, &[10, 100], &[Some(Ok(ran(10))), Some(Err("no valgrind".to_owned()))]).is_err());
    }
}
