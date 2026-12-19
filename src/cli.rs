//! The cargo subcommand.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use std::collections::BTreeMap;

use annotate_snippets::{AnnotationKind, Renderer, Snippet};
use clap::{CommandFactory, Parser, Subcommand};

use crate::diag::{Diagnostic, Diagnostics, Level};
use crate::emit::Options;
use crate::generate::{self, generate_all};
use crate::json::Pointer;
use crate::settings;

#[derive(Parser)]
#[command(name = env!("CARGO_PKG_NAME"), bin_name = "cargo honig", version, arg_required_else_help = true)]
#[command(about = concat!("cargo honig: ", env!("CARGO_PKG_DESCRIPTION")))]
#[command(after_help = concat!(
    "Exit codes:\n",
    "  0  Success\n",
    "  1  The description or the generated code is wrong\n",
    "  2  The command line or a file around the description, such as Cargo.toml, is wrong\n\n",
    "Settings of a module: ", env!("CARGO_PKG_HOMEPAGE"), "/settings.html"
))]
struct Cli {
    #[command(subcommand)]
    command: Command,
    /// Cargo.toml to use
    #[arg(short, long = "manifest-path", global = true, value_name = "PATH", default_value = "Cargo.toml")]
    manifest: PathBuf,
    /// Only print errors
    #[arg(short, long, global = true)]
    quiet: bool,
}

#[derive(Subcommand)]
enum Command {
    /// Add a module to Cargo.toml and print the `cargo add` lines that the crate needs
    Init {
        /// The description file
        spec: String,
        /// The module to add
        #[arg(long, default_value = settings::DEFAULT_MODULE)]
        module: String,
    },
    /// Generate the modules set in Cargo.toml files
    Generate {
        /// Only this module of [package.metadata.honig]
        module: Option<String>,
        /// Only this workspace member
        #[arg(short, long)]
        package: Option<String>,
        /// Write nothing: fail when a module is stale
        #[arg(long)]
        check: bool,
        /// Fail on a warning as on an error
        #[arg(long)]
        deny_warnings: bool,
    },
    /// Validate under its own OpenAPI version and print diagnostics
    Validate {
        /// A description file, or a module name for its spec. Default: all modules
        spec: Option<String>,
        /// Fail on a warning as on an error
        #[arg(long)]
        deny_warnings: bool,
    },
}

/// Why the command failed.
#[derive(Debug)]
enum Failure {
    /// A file, the manifest or the generated code.
    Generator(crate::error::Error),
    /// `init` on a manifest that already has the module: its table.
    AlreadySet(PathBuf, String),
    /// No package that the workspace command names has the modules that it asks for.
    NoMember(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Generator(e) => e.fmt(f),
            Self::AlreadySet(path, table) => write!(f, "{} already has [{table}]", path.display()),
            Self::NoMember(why) => f.write_str(why),
        }
    }
}

impl From<crate::error::Error> for Failure {
    fn from(e: crate::error::Error) -> Self {
        Self::Generator(e)
    }
}

/// The options every command shares.
#[derive(Clone)]
struct Args {
    manifest: PathBuf,
    quiet: bool,
    /// `--deny-warnings` of `generate` and `validate`.
    deny_warnings: bool,
}

impl Args {
    /// Prints a progress line on stdout. `--quiet` leaves it out and then only errors are printed.
    fn say(&self, line: std::fmt::Arguments<'_>) {
        if !self.quiet {
            println!("{line}");
        }
    }
}

/// Prints each group of `d`: its message, then each place with its line of the source and a `^` under the column, or its
/// pointer where no source is at hand. Color goes only to a terminal, and not under `NO_COLOR`.
fn print(d: &Diagnostics, quiet: bool) {
    let mut sources = BTreeMap::new();
    for group in d.groups(quiet) {
        anstream::eprintln!("{}", rendered(&group, &mut sources));
    }
}

/// The longest line of a source that a diagnostic shows, in bytes. A longer one, such as a description that is JSON on
/// one line, is no help to read, and rendering it for each diagnostic takes seconds: the pointer stands in for it.
const LONGEST_LINE: usize = 1000;

/// Returns `group` as `annotate-snippets` renders it, with the paragraphs of its message after the first unchanged at
/// the end: a block of commands there pastes into a shell. `sources` keeps the text of each file read, `None` where
/// reading failed.
fn rendered(group: &[&Diagnostic], sources: &mut BTreeMap<String, Option<String>>) -> String {
    for place in group.iter().filter_map(|d| d.place.as_ref()) {
        sources.entry(place.file.clone()).or_insert_with(|| crate::disk::read(Path::new(&place.file)).ok());
    }
    let Some(first) = group.first() else { return String::new() };
    let level = match first.level {
        Level::Error => annotate_snippets::Level::ERROR,
        Level::Warning => annotate_snippets::Level::WARNING,
    };
    let (title, rest) = first.message.split_once("\n\n").map_or((first.message.as_str(), None), |(t, r)| (t, Some(r)));
    let mut report = annotate_snippets::Group::with_title(level.primary_title(title));
    for d in group {
        let line = d.place.as_ref().and_then(|place| {
            let text = sources.get(&place.file)?.as_deref()?;
            let index = usize::try_from(place.line).ok()?.checked_sub(1)?;
            Some((place, text.lines().nth(index).filter(|line| line.len() <= LONGEST_LINE)?))
        });
        report = match line {
            Some((place, line)) => {
                let mark = AnnotationKind::Primary.span(span(line, place.column));
                let mark = if d.pointer.is_root() { mark } else { mark.label(d.pointer.as_str()) };
                let start = usize::try_from(place.line).unwrap_or(usize::MAX);
                report.element(Snippet::source(line).line_start(start).path(place.file.as_str()).annotation(mark))
            }
            None => report.element(annotate_snippets::Level::NOTE.message(format!("at {}", d.at()))),
        };
    }
    let rendered = Renderer::styled().render(&[report]);
    match rest {
        Some(rest) => format!("{rendered}\n\n{rest}"),
        None => rendered,
    }
}

/// Returns the bytes of `line` that a mark covers: the character at `column`, counted from 1, or the line without its
/// indent when there is no column.
fn span(line: &str, column: Option<u64>) -> std::ops::Range<usize> {
    let column = column.and_then(|c| usize::try_from(c).ok()?.checked_sub(1));
    match column.and_then(|c| line.char_indices().nth(c)) {
        Some((start, char)) => start..start + char.len_utf8(),
        None => {
            let start = line.len() - line.trim_start().len();
            start..line.trim_end().len().max(start)
        }
    }
}

fn dispatch(command: Command, args: &Args) -> Result<ExitCode, Failure> {
    match command {
        Command::Validate { spec, deny_warnings } => validate(spec.as_deref(), &Args { deny_warnings, ..args.clone() }),
        Command::Init { spec, module } => init(&spec, &module, args),
        Command::Generate { module, package, check, deny_warnings } => {
            in_members(check, module.as_deref(), package.as_deref(), &Args { deny_warnings, ..args.clone() })
        }
    }
}

/// Validates the description file `target`. When `target` is a module, or is absent, it validates the spec files
/// of that module, or of every module.
fn validate(target: Option<&str>, args: &Args) -> Result<ExitCode, Failure> {
    let names_module = |name: &str| {
        settings::Manifest::load(&args.manifest)
            .is_ok_and(|m| settings::modules(&m, &args.manifest).is_ok_and(|ms| ms.iter().any(|x| x.name() == name)))
    };
    let specs = match target {
        Some(spec) if !names_module(spec) => vec![PathBuf::from(spec)],
        only => {
            let manifest = settings::Manifest::load(&args.manifest)?;
            let modules = settings::modules(&manifest, &args.manifest)?;
            let mut specs = vec![];
            for module in modules.into_iter().filter(|m| only.is_none_or(|o| m.name() == o)) {
                specs.extend(settings::settings(module, &args.manifest)?.spec_paths()?);
            }
            specs
        }
    };
    let mut failed = false;
    for spec in specs {
        let mut diagnostics = crate::load::validate_path(&spec, &crate::disk::read);
        if args.deny_warnings {
            diagnostics.deny_warnings();
        }
        print(&diagnostics, args.quiet);
        if diagnostics.has_errors() {
            failed = true;
        } else {
            args.say(format_args!("ok: {}", spec.display()));
        }
    }
    Ok(if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS })
}

/// Generates or checks the manifest of `args`. At a virtual workspace manifest, that is each member with
/// `[package.metadata.honig.*]`, or the member `package`. With a `module`, only the members that have it.
fn in_members(check: bool, module: Option<&str>, package: Option<&str>, args: &Args) -> Result<ExitCode, Failure> {
    let manifest = settings::Manifest::load(&args.manifest)?;
    let Some(members) = manifest.members() else {
        if let Some(p) = package.filter(|p| manifest.package_name() != Some(*p)) {
            let name = manifest.package_name().unwrap_or("this package");
            return Err(Failure::NoMember(format!("{} is `{name}`, not `{p}`", args.manifest.display())));
        }
        return generate_or_check(check, module, args);
    };
    let mut chosen = vec![];
    for path in members {
        let member = settings::Manifest::load(path)?;
        let has_module =
            |name: &str| settings::modules(&member, path).is_ok_and(|ms| ms.iter().any(|m| m.name() == name));
        if member.table().is_some()
            && package.is_none_or(|p| member.package_name() == Some(p))
            && module.is_none_or(has_module)
        {
            chosen.push(path.clone());
        }
    }
    if chosen.is_empty() {
        let what = match (package, module) {
            (Some(p), Some(m)) => format!("member `{p}` with the module `{m}`"),
            (Some(p), None) => format!("member `{p}` with [package.metadata.honig.*]"),
            (None, Some(m)) => format!("member with the module `{m}`"),
            (None, None) => "member with [package.metadata.honig.*]".to_owned(),
        };
        return Err(Failure::NoMember(format!("the workspace {} has no {what}", args.manifest.display())));
    }
    let mut code = ExitCode::SUCCESS;
    for manifest in chosen {
        let member = Args { manifest, ..args.clone() };
        if generate_or_check(check, module, &member)? != ExitCode::SUCCESS {
            code = ExitCode::FAILURE;
        }
    }
    Ok(code)
}

/// One module generated in memory: its settings and its files.
struct Module {
    cfg: settings::Settings,
    generated: generate::Generated,
}

/// The modules generated in memory, `honig` features that all of them need and the crates they refer to.
struct Plan {
    runtime: Vec<&'static str>,
    crates: Vec<&'static str>,
    selected: Vec<Module>,
}

/// Generates or checks every module, or only the module `only`.
///
/// the `honig` dependency serves every module. So it needs the features of every module, also when `only` writes one
/// module. Nothing is written when it lacks one. A crate without the dependency gets its modules and a hint.
fn generate_or_check(check: bool, only: Option<&str>, args: &Args) -> Result<ExitCode, Failure> {
    let manifest = settings::Manifest::load(&args.manifest)?;
    let Some(Plan { runtime, crates, selected }) = generate_modules(&manifest, only, args)? else {
        return Ok(ExitCode::FAILURE);
    };
    print_diagnostics(&selected, args);
    if check || manifest.runtime().is_some() {
        crate::manifest::check_dependencies(&manifest, &runtime, &crates)?;
    }
    if check {
        return Ok(check_modules(&selected, args));
    }
    write_modules(&selected, &runtime, &crates, args)
}

/// Returns every module generated in memory, and `honig` features that all of them need. Only the module `only` is
/// kept, when there is one. `None` when a module does not generate: its diagnostics are printed.
fn generate_modules(manifest: &settings::Manifest, only: Option<&str>, args: &Args) -> Result<Option<Plan>, Failure> {
    let modules = settings::modules(manifest, &args.manifest)?;
    settings::ensure_module(&modules, only)?;
    let (mut runtime, mut crates): (Vec<&'static str>, Vec<&'static str>) = (vec![], vec![]);
    let mut selected = vec![];
    let mut outputs: Vec<(PathBuf, String)> = vec![];
    for module in modules {
        let cfg = settings::settings(module, &args.manifest)?;
        if let Some((_, other)) = outputs.iter().find(|(out, _)| *out == cfg.output) {
            return Err(Failure::Generator(crate::error::Error::Module {
                table: cfg.table.clone(),
                message: format!(
                    "generates into `{}` like [{other}]. Give each module its own `output`",
                    cfg.output.display()
                ),
            }));
        }
        outputs.push((cfg.output.clone(), cfg.table.clone()));
        let opts = options(&cfg, module, manifest)?;
        let mut generated = match generate_all(&cfg.spec_paths()?, &opts) {
            Ok(g) => g,
            Err(d) => {
                print(&d, false);
                if only.is_some_and(|o| module.name() != o) {
                    eprintln!("[{}] does not generate: Cargo.toml needs honig features of every module", cfg.table);
                }
                return Ok(None);
            }
        };
        if args.deny_warnings && generated.diagnostics.deny_warnings() {
            print(&generated.diagnostics, false);
            return Ok(None);
        }
        // `honig` features every module needs: the halves and the codecs of its description.
        for feature in &generated.runtime_features {
            if !runtime.contains(feature) {
                runtime.push(feature);
            }
        }
        for name in &generated.crates {
            if !crates.contains(name) {
                crates.push(name);
            }
        }
        if only.is_none_or(|o| module.name() == o) {
            selected.push(Module { cfg, generated });
        }
    }
    Ok(Some(Plan { runtime, crates, selected }))
}

/// Prints the diagnostics of each module.
fn print_diagnostics(selected: &[Module], args: &Args) {
    for module in selected {
        print(&module.generated.diagnostics, args.quiet);
    }
}

/// Runs `check`: fails when a module differs from what `generate` would write.
fn check_modules(selected: &[Module], args: &Args) -> ExitCode {
    let stale: Vec<String> = selected
        .iter()
        .flat_map(|m| generate::stale(&m.cfg.output_path(), &m.cfg.root_path(), &m.generated.files))
        .collect();
    let outputs: Vec<String> = selected.iter().map(|m| m.cfg.output_path().display().to_string()).collect();
    if stale.is_empty() {
        args.say(format_args!("up to date: {}", outputs.join(", ")));
        return ExitCode::SUCCESS;
    }
    eprintln!("stale generated code in {}:", outputs.join(", "));
    for s in stale {
        eprintln!("  {s}");
    }
    eprintln!("run `cargo honig generate`");
    ExitCode::FAILURE
}

/// Runs `generate`: writes each module.
fn write_modules(selected: &[Module], runtime: &[&str], crates: &[&str], args: &Args) -> Result<ExitCode, Failure> {
    // A file `src/<module>.rs` of yours next to the directory would make `mod <module>;` ambiguous. Nothing is written
    // then. One that Honig wrote is the root of the module, or a root that an earlier run wrote there.
    let beside = |m: &&Module| m.cfg.output_path().with_extension("rs");
    if let Some(m) =
        selected.iter().find(|m| crate::disk::is_file(&beside(m)) && !crate::disk::is_generated(&beside(m)))
    {
        return Err(Failure::Generator(crate::error::Error::Module {
            table: m.cfg.table.clone(),
            message: format!(
                "generates into `{}`, but `{}.rs` already exists. Rename the table or set `output`",
                m.cfg.output.display(),
                m.cfg.output.display()
            ),
        }));
    }
    let before: Vec<Option<String>> =
        selected.iter().map(|m| crate::disk::read(&m.cfg.output_path().join("server.rs")).ok()).collect();
    for m in selected {
        crate::disk::write_module(&m.cfg.output_path(), &m.cfg.root_path(), &m.generated.files)?;
    }
    for m in selected {
        args.say(format_args!(
            "generated {} ({} operations, {} types)",
            m.cfg.output_path().display(),
            m.generated.operations,
            m.generated.types
        ));
    }
    if !args.quiet {
        for (m, before) in selected.iter().zip(&before) {
            new_handlers(m, before.as_deref());
        }
        let cfgs: Vec<&settings::Settings> = selected.iter().map(|m| &m.cfg).collect();
        hints(&cfgs, runtime, crates, &args.manifest);
    }
    Ok(ExitCode::SUCCESS)
}

/// Tells the user what is still missing in their crate. `runtime` lists the `honig` features that the modules need.
/// The missing dependencies come last as bare `cargo add` lines, so the block pastes into a shell.
fn hints(cfgs: &[&settings::Settings], runtime: &[&str], crates: &[&str], manifest: &Path) {
    let deps = settings::Manifest::load(manifest).unwrap_or_default();
    for cfg in cfgs {
        if let Some(hint) = undeclared(cfg) {
            eprintln!("{hint}");
        }
    }
    let lines = crate::manifest::missing_dependencies(&deps, runtime, crates).unwrap_or_default();
    if !lines.is_empty() {
        eprintln!("hint: generated code needs these dependencies. Run:\n\n{}", lines.join("\n"));
    }
}

/// The hint to declare the module of `cfg` in its parent, when the parent does not. The parent of `src/api` is
/// `src/lib.rs` or `src/main.rs`, and the parent of `src/api/public` is `src/api/mod.rs` or `src/api.rs`.
fn undeclared(cfg: &settings::Settings) -> Option<String> {
    let module = module_name(cfg);
    let output = cfg.output_path();
    let dir = output.parent()?;
    let src = cfg.root.join("src");
    let parents = if dir == src {
        [src.join("lib.rs"), src.join("main.rs")]
    } else {
        [dir.join(crate::disk::ROOT_FILE), dir.with_extension("rs")]
    };
    let declared = parents
        .iter()
        .filter_map(|p| crate::disk::read(p).ok())
        .any(|t| t.contains(&format!("mod {module};")) || t.contains(&format!("mod {module} ")));
    let shown = |p: &Path| p.strip_prefix(&cfg.root).unwrap_or(p).display().to_string();
    let [first, second] = &parents;
    (!declared).then(|| format!("hint: add `pub mod {module};` to {} (or {})", shown(first), shown(second)))
}

/// Returns the name that the crate refers to the module of `cfg` by: the last part of its `output`.
/// Returns what the settings `cfg` of `module` in `manifest` generate.
fn options(
    cfg: &settings::Settings,
    module: settings::Module<'_>,
    manifest: &settings::Manifest,
) -> Result<Options, crate::error::Error> {
    Ok(Options {
        client: cfg.client,
        server: cfg.server,
        tests: cfg.tests,
        keep_unknown: cfg.keep_unknown,
        operations: cfg.operations.clone(),
        overlays: cfg.overlay_paths(),
        rust: crate::emit::rust::Options {
            derives: cfg.derives.clone(),
            libs: settings::format_libs(module)?,
            binary: cfg.binary,
            crates: manifest.dependency_names(),
        },
    })
}

/// Returns the first module of a crate given as files in memory by path: its `Cargo.toml` and the descriptions and
/// overlays that it lists. `Cargo.toml` is read alone: no workspace, no `cargo metadata`.
///
/// Beside the module and its output it returns why the `honig` dependency does not fit the module, as `generate`
/// would refuse it: a page that fills in the features needs no second run.
///
/// # Errors
/// A setting is wrong or a file is missing, reported against `Cargo.toml`. Otherwise as [`generate_all`].
pub fn generate_files(
    files: &[(String, String)],
) -> Result<(generate::Generated, PathBuf, Option<Diagnostic>), Diagnostics> {
    let path = Path::new("Cargo.toml");
    let read = |p: &Path| {
        files.iter().find(|(name, _)| Path::new(name) == p).map(|(_, text)| text.clone()).ok_or_else(|| {
            let source = std::io::Error::new(std::io::ErrorKind::NotFound, "no such file");
            crate::error::Error::Io { path: p.to_path_buf(), source }
        })
    };
    let text = read(path).map_err(|e| Diagnostics(vec![Diagnostic::error(Pointer::root(), e.to_string())]))?;
    let refused = |e: crate::error::Error| Diagnostics(vec![settings::diagnostic(&e, &text, path)]);
    let manifest = settings::Manifest::parse(&text).map_err(refused)?;
    let module = *settings::modules(&manifest, path)
        .map_err(refused)?
        .first()
        .ok_or_else(|| refused(crate::error::Error::NoTable(path.to_path_buf())))?;
    let cfg = settings::settings(module, path).map_err(refused)?;
    let opts = options(&cfg, module, &manifest).map_err(refused)?;
    let generated = generate::generate_from(&cfg.spec, &opts, &read)?;
    let runtime = crate::manifest::check_dependencies(&manifest, &generated.runtime_features, &generated.crates)
        .err()
        .map(|e| settings::diagnostic(&e, &text, path));
    Ok((generated, cfg.output, runtime))
}

fn module_name(cfg: &settings::Settings) -> String {
    cfg.output.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

/// Prints the method of each operation that `before`, the server of a module before `generate`, lacks: the handler that
/// your `impl` must add, after the `use` line that its paths need. A module generated for the first time prints none.
fn new_handlers(m: &Module, before: Option<&str>) {
    let Some(before) = before else { return };
    let mut new = m.generated.handlers.iter().filter(|h| !before.contains(&format!("fn {}(", h.name))).peekable();
    if new.peek().is_some() {
        eprintln!("hint: the handlers below need `use {}::{{self as api, operations as ops}};`", module_path(&m.cfg));
    }
    for h in new {
        eprintln!("hint: add the handler of the new operation `{}` to your `impl api::{}`:", h.name, h.server_trait);
        eprintln!("{}", h.code);
    }
}

/// Returns the path of the module of `cfg` from the crate root, such as `crate::api::internal` for `src/api/internal`.
/// An output outside `src` has no path that `generate` can know: the module name stands for it.
fn module_path(cfg: &settings::Settings) -> String {
    use std::path::Component;
    let parts: Option<Vec<_>> = (cfg.output.components())
        .filter(|c| *c != Component::CurDir)
        .map(|c| match c {
            Component::Normal(part) => Some(part.to_string_lossy()),
            Component::Prefix(_) | Component::RootDir | Component::CurDir | Component::ParentDir => None,
        })
        .collect();
    match parts.as_deref() {
        Some([src, below @ ..]) if src == "src" && !below.is_empty() => format!("crate::{}", below.join("::")),
        _ => module_name(cfg),
    }
}

fn init(spec: &str, module: &str, args: &Args) -> Result<ExitCode, Failure> {
    let text = crate::disk::read(&args.manifest)?;
    let manifest = settings::Manifest::load(&args.manifest)?;
    let table = format!("{}.{module}", settings::ROOT);
    if let Some(message) = settings::invalid_module_name(module) {
        return Err(crate::error::Error::Module { table, message }.into());
    }
    if manifest.table().is_some_and(|t| t.contains_key(module)) {
        return Err(Failure::AlreadySet(args.manifest.clone(), table));
    }
    let out = format!("{}\n\n{}", text.trim_end(), settings::init_table(&spec.replace('\\', "/"), module));
    crate::disk::write(&args.manifest, &out)?;
    // Each command is a line of its own, so the block pastes into a shell.
    args.say(format_args!("added [{table}] to {}, run these commands next:\n", args.manifest.display()));
    // What `generate` will ask for. A description that does not generate yet needs the halves and every crate.
    let written = settings::Manifest::load(&args.manifest)?;
    let all = || (vec!["client", "server"], crate::emit::rust::needs::CRATES.map(|(name, _)| name).to_vec());
    let (needed, crates) = generate_modules(&written, None, args)?.map_or_else(all, |p| (p.runtime, p.crates));
    // Another version of Honig gets its own error from `generate`.
    for line in crate::manifest::missing_dependencies(&manifest, &needed, &crates).unwrap_or_default() {
        args.say(format_args!("{line}"));
    }
    args.say(format_args!("cargo honig generate"));
    Ok(ExitCode::SUCCESS)
}

/// Runs `cargo honig` with `args`, the command line after the name of the program.
pub fn run(args: impl IntoIterator<Item = String>) -> ExitCode {
    let mut args: Vec<String> = args.into_iter().collect();
    // Cargo runs `cargo-<name> <name> <args>` for `cargo <name> <args>`.
    if args.first().is_some_and(|a| a == "honig") {
        args.remove(0);
    }
    let cli = match Cli::try_parse_from(std::iter::once(String::from("cargo honig")).chain(args)) {
        Ok(cli) => cli,
        // `--help` and `--version` are errors to clap that exit with 0.
        Err(e) => {
            e.print().ok();
            return ExitCode::from(u8::try_from(e.exit_code()).unwrap_or(2));
        }
    };
    let args = Args { manifest: cli.manifest, quiet: cli.quiet, deny_warnings: false };
    match dispatch(cli.command, &args) {
        Ok(code) => code,
        Err(e) => {
            print_failure(&e, &args.manifest);
            ExitCode::from(2)
        }
    }
}

/// Prints `e`: with its line of `manifest` when it is a setting found there.
fn print_failure(e: &Failure, manifest: &Path) {
    let placed = match (e, crate::disk::read(manifest)) {
        (Failure::Generator(e), Ok(text)) => {
            Some(settings::diagnostic(e, &text, manifest)).filter(|d| d.place.is_some())
        }
        _ => None,
    };
    match placed {
        Some(d) => anstream::eprintln!("{}", rendered(&[&d], &mut BTreeMap::new())),
        None => eprintln!("error: {e}"),
    }
}

/// Returns the `--help` of `cargo honig`, or of its `command`. Unwrapped: a dependency that turns on the `wrap_help` of clap would wrap it to the
/// terminal, and the book contains it as written.
#[must_use]
pub fn usage(command: Option<&str>) -> String {
    let args = std::iter::once("cargo honig").chain(command).chain(["--help"]);
    Cli::command().term_width(0).try_get_matches_from(args).err().map(|e| e.render().to_string()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::{generate_files, module_path, span, undeclared};
    use crate::settings::Settings;

    /// A mark covers the character at its column, or the line without its indent.
    #[test]
    fn a_mark_covers_its_character_or_the_line() {
        assert_eq!((span("ab", Some(2)), span("  sku: 1 ", None)), (1..2, 2..8));
    }

    /// A module under `src` has its path from the crate root. Any other module has only its name.
    #[test]
    fn a_module_under_src_has_its_path_from_the_crate_root() {
        let path = |output: &str| module_path(&Settings { output: output.into(), ..Settings::default() });
        assert_eq!((path("src/api/internal"), path("./src/api")), ("crate::api::internal".into(), "crate::api".into()));
        assert_eq!((path("src"), path("generated/api")), ("src".into(), "api".into()));
    }

    /// A nested output is declared in its parent module, not in `src/lib.rs`.
    #[test]
    #[expect(clippy::disallowed_methods, reason = "removes the folder of the test")]
    fn the_hint_names_the_parent_of_a_nested_output() {
        let root = std::env::temp_dir().join(format!("honig-parent-hint-{}", std::process::id()));
        let cfg =
            Settings { root: root.clone(), output: ["src", "api", "public"].iter().collect(), ..Settings::default() };
        assert_eq!(undeclared(&cfg).as_deref(), Some("hint: add `pub mod public;` to src/api/mod.rs (or src/api.rs)"));
        crate::disk::write(&root.join("src").join("api").join("mod.rs"), "pub mod public;\n").unwrap();
        assert_eq!(undeclared(&cfg), None);
        let top = Settings { root: root.clone(), output: "src/api".into(), ..Settings::default() };
        assert_eq!(undeclared(&top).as_deref(), Some("hint: add `pub mod api;` to src/lib.rs (or src/main.rs)"));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_crate_in_memory_gets_the_dependency_error_beside_its_module() {
        let version = crate::emit::rust::RUNTIME_VERSION;
        let manifest = format!(
            "[dependencies]\nhonig = {{ version = \"={version}\", features = [] }}\nserde = \"1\"\nserde_json = \"1\"\n\n\
            [package.metadata.honig.api]\ndescriptions = [\"shop.yaml\"]\n"
        );
        let description = "openapi: 3.2.0\ninfo: { title: Shop, version: '1' }\npaths:\n  /products:\n    get:\n      \
            operationId: listProducts\n      responses:\n        '204': { description: none }\n";
        let files = [("Cargo.toml".to_owned(), manifest), ("shop.yaml".to_owned(), description.to_owned())];
        let (generated, _, runtime) = generate_files(&files).unwrap();
        assert!(generated.files.iter().any(|(name, _)| name == "mod.rs"));
        assert!(generated.diagnostics.0.is_empty(), "{:?}", generated.diagnostics);
        let runtime = runtime.map(|d| d.to_string()).unwrap_or_default();
        let expected =
            "error: Cargo.toml:2:1: generated code needs these dependencies. Run:\n\ncargo add honig --features";
        assert!(runtime.starts_with(expected), "{runtime}");
    }

    /// The first diagnostic of a crate in memory, as the CLI prints it.
    fn first_problem(settings: &str, descriptions: &[(&str, &str)]) -> String {
        let manifest =
            format!("[dependencies]\nserde = \"1\"\nserde_json = \"1\"\n\n[package.metadata.honig.api]\n{settings}");
        let mut files = vec![("Cargo.toml".to_owned(), manifest)];
        files.extend(descriptions.iter().map(|(name, text)| ((*name).to_owned(), (*text).to_owned())));
        let diagnostics = match generate_files(&files) {
            Ok((generated, _, _)) => generated.diagnostics,
            Err(diagnostics) => diagnostics,
        };
        diagnostics.0.first().map(ToString::to_string).unwrap_or_default()
    }

    #[test]
    fn a_problem_prints_the_file_line_and_column_of_its_place() {
        let shop = [
            "openapi: 3.2.0",
            "info: { title: Shop, version: '1' }",
            "paths:",
            "  /products:",
            "    get:",
            "      responses:",
            "        '200':",
            "          description: ok",
            "          content:",
            "            application/json:",
            "              schema: { type: strin }\n",
        ]
        .join("\n");
        let shop = shop.as_str();
        let one = "descriptions = [\"shop.yaml\"]\n";
        assert_eq!(
            first_problem(&format!("{one}clinet = true\n"), &[("shop.yaml", shop)]),
            "error: Cargo.toml:7:1: [package.metadata.honig.api] has no setting `clinet`. The settings are descriptions, \
            output, mod_rs, client, server, operations, tests, keep_unknown_properties, overlays, formats, derives"
        );
        assert_eq!(
            first_problem(&format!("{one}client = 3\n"), &[("shop.yaml", shop)]),
            "error: Cargo.toml:7:1: [package.metadata.honig.api] `client` must be true, false or a table with \
            allow_unknown_values, found 3"
        );
        assert_eq!(first_problem("descriptions = [", &[]), "error: Cargo.toml:6:17: unclosed array, expected `]`");
        assert_eq!(
            first_problem(one, &[("shop.yaml", shop)]),
            "error: shop.yaml:11: /paths/~1products/get/responses/200/content/application~1json/schema/type: unknown \
            type \"strin\": use one of null, boolean, object, array, number, integer, string"
        );
        assert_eq!(
            first_problem(one, &[("shop.yaml", "openapi: 3.2.0\ninfo:\n  title: Shop\n   version: '1'\n")]),
            "error: shop.yaml:4:11: invalid YAML: mapping values are not allowed in this context"
        );
        let json = "descriptions = [\"shop.json\"]\n";
        assert_eq!(
            first_problem(json, &[("shop.json", "{\n  \"openapi\": \"3.2.0\",\n  \"paths\": {,}\n}\n")]),
            "error: shop.json:3:13: invalid JSON: key must be a string"
        );
    }
}
