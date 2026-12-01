use quality_core::language::{Language, language_of};
use std::{ffi::OsString, path::Path, process::ExitCode};

mod build_cache;
#[cfg(test)]
mod build_cache_tests;
mod child_env;
#[cfg(test)]
mod child_env_tests;
mod cli;
#[cfg(test)]
mod cli_tests;
mod clojure;
mod copies;
mod engine;
mod golang;
mod interrupts;
mod java;
pub mod lua;
mod lua_worker;
mod metrics;
mod operators;
mod python;
pub mod queue;
mod rust_suite;
mod scratch;
pub mod sites;
pub use metrics::{
    ChangedInput, ChangedInputs, TestInputScope, test_input_digest, test_input_digest_with,
};
pub mod slot;
mod typescript;
mod workers;

pub fn mutates(_language: quality_core::language::Language) -> bool {
    true
}

pub fn run(args: &[OsString]) -> ExitCode {
    run_with_clock(args, || {
        quality_core::chrono::Local::now()
            .to_rfc3339_opts(quality_core::chrono::SecondsFormat::Secs, false)
    })
}

pub fn run_with_clock(args: &[OsString], clock: impl Fn() -> String + Sync) -> ExitCode {
    let args: Vec<String> = args
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    const HELP: &str = include_str!("../../../fixtures/mutate/help.txt");
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let options = match cli::parse(&args) {
        Ok(options) => options,
        Err(error) => {
            eprint!("{error}\n\n{HELP}");
            return ExitCode::from(1);
        }
    };
    let root = options.scope.project_root();
    if let Err(error) = validate_outside(&root, &options.copies) {
        eprint!("{error}\n\n{HELP}");
        return ExitCode::from(1);
    }
    if let Err(error) = scratch::sweep(&root) {
        eprintln!("Cannot sweep abandoned mutation scratch: {error}");
    }
    let _armed = interrupts::Armed::new();
    println!("Isolation: {}", copies::describe());
    println!("Build cache: {}", build_cache::describe());
    let code = run_mutation(&root, &options, clock);
    if let Some(signum) = interrupts::pending() {
        scratch::discard_all();
        eprintln!(
            "Interrupted by {}; unfinished files keep their previous snapshots.",
            interrupts::name(signum)
        );
        return ExitCode::from((128 + signum) as u8);
    }
    code
}

fn validate_outside(root: &Path, requested: &[String]) -> Result<(), String> {
    let outside = copies::resolve_outside(root, requested)?;
    copies::remember_outside(root, &outside);
    Ok(())
}

pub fn shares_queue(file: &Path, test_command: Option<&str>, select_specs: bool) -> bool {
    language_of(file) == Some(Language::Lua) && test_command.is_none() && !select_specs
}

fn run_mutation(
    root: &Path,
    options: &cli::Options,
    clock: impl Fn() -> String + Sync,
) -> ExitCode {
    let mut files = if options.flag("--changed") {
        options
            .scope
            .select_changed(&options.positionals, &mut std::io::stderr())
    } else {
        options
            .scope
            .select(&options.positionals, &mut std::io::stderr())
    };
    files.retain(|path| {
        if quality_core::language::language_of(path).is_none() {
            eprintln!("Skipping {}; it is not a source file.", path.display());
            return false;
        }
        if quality_core::language::is_test_file(path) {
            eprintln!("Skipping test file {}", path.display());
            false
        } else {
            true
        }
    });
    if files.is_empty() {
        eprintln!("No source files to mutate.");
        return ExitCode::SUCCESS;
    }
    if !options.flag("--scan")
        && let Err(error) = engine::check_backups(root)
    {
        eprintln!("{error}");
        return ExitCode::from(2);
    }
    let mut timings = engine::Timings::default();
    let prepared = match engine::prepare(root, options, &files, &mut timings) {
        Ok(value) => value,
        Err(code) => return ExitCode::from(code as u8),
    };
    let started = std::time::Instant::now();
    let status = engine::mutate(root, options, prepared, clock, &mut timings);
    if !options.flag("--scan") {
        timings.add("mutation-run", started.elapsed());
    }
    if options.flag("--timings") {
        eprint!("{}", timings.summary());
    }
    ExitCode::from(status as u8)
}
