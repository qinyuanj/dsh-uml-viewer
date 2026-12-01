use crate::{
    cli::Options,
    clojure, golang, interrupts,
    isolation::{self, Failure, View},
    java,
    lua::{self, Index},
    metrics::{self, DecideContext, Decision, PublishRequest, TestInputScope},
    python,
    sites::{self, Form, Site},
    typescript,
    workers::{self, Workers},
};
use quality_core::{
    coverage::{Records, parse_lcov},
    grammar::read_source,
    language::{Language, language_of},
    paths::resolve,
    runner::{modules_with, nearest},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Default)]
pub struct Timings {
    phases: Vec<(String, f64, usize)>,
}
impl Timings {
    pub fn add(&mut self, phase: &str, elapsed: Duration) {
        let seconds = elapsed.as_secs_f64();
        if let Some(entry) = self.phases.iter_mut().find(|(name, _, _)| name == phase) {
            entry.1 += seconds;
            entry.2 += 1;
        } else {
            self.phases.push((phase.to_string(), seconds, 1));
        }
    }
    pub fn summary(&self) -> String {
        self.phases
            .iter()
            .map(|(name, seconds, count)| {
                format!(
                    "timing {name}: {seconds:.1}s total, {count} run(s), {:.2}s each\n",
                    seconds / *count as f64
                )
            })
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Command {
    Shell(String),
    Argv(Vec<String>),
}
impl Command {
    pub(crate) fn display(&self) -> String {
        match self {
            Command::Shell(command) => command.clone(),
            Command::Argv(argv) => argv
                .iter()
                .map(|argument| {
                    if !argument.is_empty()
                        && argument
                            .chars()
                            .all(|ch| ch.is_ascii_alphanumeric() || "-_./=:@,+".contains(ch))
                    {
                        argument.clone()
                    } else {
                        format!("'{}'", argument.replace('\'', "'\\''"))
                    }
                })
                .collect::<Vec<_>>()
                .join(" "),
        }
    }
    fn is_cargo_test(&self) -> bool {
        match self {
            Command::Shell(command) => crate::rust_suite::is_suite(command),
            Command::Argv(argv) => argv.starts_with(&["cargo".to_string(), "test".to_string()]),
        }
    }
    fn extend(&self, tail: &[String]) -> Self {
        match self {
            Command::Shell(command) => {
                let mut joined = command.clone();
                for argument in tail {
                    joined.push(' ');
                    joined.push_str(argument);
                }
                Command::Shell(joined)
            }
            Command::Argv(argv) => {
                let mut extended = argv.clone();
                extended.extend(tail.iter().cloned());
                Command::Argv(extended)
            }
        }
    }
}

type Baselines = BTreeMap<(Command, PathBuf), Result<(i32, Duration, String), Failure>>;

pub struct Prepared {
    pub file: PathBuf,
    pub key: String,
    pub raw: Vec<u8>,
    pub source: String,
    pub sites: Vec<Site>,
    pub forms: Vec<Form>,
    pub decisions: BTreeMap<String, Decision>,
    pub outcomes: BTreeMap<String, String>,
    pub covered: BTreeMap<String, bool>,
    pub test_input: Option<String>,
    pub test_input_scope: Option<TestInputScope>,
    pub index: Option<Index>,
}

fn plan(root: &Path, options: &Options, source: &Path) -> (Command, PathBuf) {
    if let Some(command) = options.value("--test-command") {
        return (Command::Shell(command.to_string()), root.to_path_buf());
    }
    if language_of(source) == Some(Language::Lua) {
        let module = lua_module(root, source);
        return (
            Command::Argv(lua::plan(&module, options.value("--busted-task"))),
            module,
        );
    }
    let planned = match language_of(source) {
        Some(Language::Python) => Some(python::test_plan(root, source)),
        Some(Language::TypeScript) => Some(typescript::test_plan(root, source)),
        Some(Language::Go) => Some(golang::test_plan(root, source)),
        Some(Language::Java) => Some(java::test_plan(root, source)),
        Some(Language::Clojure) => Some(clojure::test_plan(root, source)),
        _ => None,
    };
    if let Some((argv, directory)) = planned {
        return (Command::Argv(argv), directory);
    }
    (
        Command::Shell(crate::rust_suite::command()),
        nearest(source, "Cargo.toml", root).unwrap_or_else(|| root.to_path_buf()),
    )
}

fn lua_module(root: &Path, source: &Path) -> PathBuf {
    quality_core::runners::lua::modules(root, &[source.to_path_buf()])
        .into_keys()
        .next()
        .unwrap_or_else(|| root.to_path_buf())
}

pub(crate) fn execute(
    view: &View,
    root: &Path,
    cwd: &Path,
    command: &Command,
    site: Option<(&Path, &str)>,
    timeout: Option<Duration>,
) -> Result<(i32, Duration, String), Failure> {
    let run = match command {
        Command::Shell(text) => view.run(root, cwd, text, site, timeout),
        Command::Argv(argv) => view.run_argv(root, cwd, argv, site, timeout),
    };
    let result = run.map_err(|failure| match failure {
        Failure::Interrupted => Failure::Interrupted,
        Failure::Unavailable(text) => Failure::Unavailable(text),
        Failure::Message(error) => {
            Failure::Message(format!("Cannot enter the mutation isolation view: {error}"))
        }
    })?;
    if !result.output.is_empty() {
        eprint!("{}", result.output);
    }
    Ok((result.code, result.elapsed, result.output))
}

pub(crate) fn relative_from(base: &Path, path: &Path) -> Option<PathBuf> {
    let base: Vec<_> = base.components().collect();
    let path: Vec<_> = path.components().collect();
    let common = base
        .iter()
        .zip(&path)
        .take_while(|(left, right)| left == right)
        .count();
    if common == 0 {
        return None;
    }
    let mut relative = PathBuf::new();
    for _ in common..base.len() {
        relative.push("..");
    }
    relative.extend(path[common..].iter());
    Some(relative)
}

pub(crate) fn command_path(directory: &Path, path: &Path) -> String {
    if cfg!(windows) {
        relative_from(&resolve(directory), &resolve(path))
            .unwrap_or_else(|| resolve(path))
            .display()
            .to_string()
    } else {
        path.to_string_lossy().into_owned()
    }
}

pub(crate) fn diagnostic_label(root: &Path, package: &Path) -> String {
    let root = resolve(root);
    let package = resolve(package);
    let relative = relative_from(&root, &package).unwrap_or(package);
    let label = if relative.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        relative
    };
    quality_core::process::cmd_quote(&label.display().to_string())
}

fn quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
}

fn collect_reports(directory: &Path, records: &mut Records) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let mut paths: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_reports(&path, records);
        } else if path.file_name().is_some_and(|name| name == "lcov.info")
            && let Ok(text) = fs::read_to_string(path)
        {
            records.update(parse_lcov(&text));
        }
    }
}

fn collect_crapper_reports(directory: &Path, fresh: &[&str], records: &mut Records) {
    let mut crapper = Records::default();
    collect_reports(directory, &mut crapper);
    for (source, lines) in crapper.iter() {
        let reusable = language_of(Path::new(source))
            .is_some_and(|language| language == Language::Lua || fresh.contains(&language.name()));
        if reusable {
            records.insert(source.clone(), lines.clone());
        }
    }
}

#[derive(Default)]
struct Coverage {
    records: Records,
    indexes: BTreeMap<PathBuf, Index>,
    native: Option<quality_core::native_coverage::NativeReports>,
    java: Option<Vec<(String, BTreeSet<usize>)>>,
    modules: Vec<ModuleCoverage>,
}

struct ModuleCoverage {
    root: PathBuf,
    language: Language,
    native: quality_core::native_coverage::NativeReports,
    java: Vec<(String, BTreeSet<usize>)>,
}

fn coverage(root: &Path, options: &Options, files: &[PathBuf]) -> Result<Coverage, i32> {
    let mut coverage = Coverage::default();
    let reuse = options.flag("--use-existing-coverage") || options.flag("--reuse-coverage");
    let standard =
        options.value("--test-command").is_none() && options.value("--coverage-command").is_none();
    if standard && !reuse {
        let lua_files: Vec<PathBuf> = files
            .iter()
            .filter(|file| language_of(file) == Some(Language::Lua))
            .cloned()
            .collect();
        for (module, sources) in quality_core::runners::lua::modules(root, &lua_files) {
            let started = std::time::Instant::now();
            let view = View::lua_collection(root).map_err(|error| {
                eprintln!("Cannot create a mutation view: {error}");
                1
            })?;
            let index = lua::collect(
                &view,
                &lua::Request {
                    root,
                    module: &module,
                    sources: &sources,
                    busted_task: options.value("--busted-task"),
                    shards: None,
                },
            )
            .map_err(|error| {
                eprintln!("{error}");
                2
            })?;
            eprintln!(
                "timing lua-coverage: {:.1}s",
                started.elapsed().as_secs_f64()
            );
            coverage.indexes.insert(module, index);
        }
    }
    if reuse {
        collect_reports(&root.join("coverage"), &mut coverage.records);
        collect_reports(&root.join("target/coverage"), &mut coverage.records);
        collect_native(root, files, None, &mut coverage)?;
        return Ok(coverage);
    }
    if !standard {
        let command = options.value("--coverage-command");
        let Some(command) = command else {
            let (stale, fresh) = stale_coverage_files(root, files, None);
            report_reused(&fresh);
            collect_crapper_reports(&root.join("coverage"), &fresh, &mut coverage.records);
            collect_crapper_reports(&root.join("target/coverage"), &fresh, &mut coverage.records);
            python_coverage(root, &stale, &mut coverage.records)?;
            typescript_coverage(root, &stale, &mut coverage.records)?;
            collect_native(root, files, Some(&stale), &mut coverage)?;
            return Ok(coverage);
        };
        let removal = if cfg!(windows) {
            "del /f /q coverage\\lcov.info coverage\\luacov.stats.out luacov.stats.out 2>nul & "
        } else {
            "rm -f coverage/lcov.info coverage/luacov.stats.out luacov.stats.out\n"
        };
        let job = (
            root.to_path_buf(),
            format!("{removal}{command}"),
            PathBuf::from("coverage/lcov.info"),
        );
        let view = View::new(root).map_err(|error| {
            eprintln!("{error}");
            2
        })?;
        let result = view
            .run(root, &job.0, &job.1, None, None)
            .map_err(|error| {
                eprintln!("Isolation unavailable: {error}");
                1
            })?;
        eprint!("{}", result.output);
        if result.code != 0 {
            eprintln!("Coverage command exited {}.", result.code);
            return Err(2);
        }
        let report = isolation::report_path(&view, &job.2);
        let fresh = quality_core::coverage::read_fresh_lcov(&report, root).map_err(|error| {
            eprintln!("Required LCOV report invalid or unavailable: {error}");
            2
        })?;
        coverage.records.update(fresh);
        collect_custom_native(root, files, &mut coverage, &view)?;
        return Ok(coverage);
    }
    let (stale, fresh) = stale_coverage_files(root, files, None);
    report_reused(&fresh);
    collect_crapper_reports(&root.join("coverage"), &fresh, &mut coverage.records);
    collect_crapper_reports(&root.join("target/coverage"), &fresh, &mut coverage.records);
    rust_coverage(root, &stale, &mut coverage.records)?;
    python_coverage(root, &stale, &mut coverage.records)?;
    typescript_coverage(root, &stale, &mut coverage.records)?;
    collect_native(root, files, Some(&stale), &mut coverage)?;
    Ok(coverage)
}

fn stale_coverage_files(
    root: &Path,
    files: &[PathBuf],
    command: Option<&str>,
) -> (Vec<PathBuf>, Vec<&'static str>) {
    let remaining: Vec<PathBuf> = files
        .iter()
        .filter(|file| language_of(file) != Some(Language::Lua))
        .cloned()
        .collect();
    let stale_languages: BTreeSet<Language> =
        quality_core::runner::stale_files(root, &remaining, command)
            .iter()
            .filter_map(|file| language_of(file))
            .collect();
    let fresh: Vec<&'static str> = remaining
        .iter()
        .filter_map(|file| language_of(file))
        .filter(|language| !stale_languages.contains(language))
        .map(Language::name)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let stale = remaining
        .iter()
        .filter(|file| language_of(file).is_some_and(|l| stale_languages.contains(&l)))
        .cloned()
        .collect();
    (stale, fresh)
}

fn report_reused(fresh: &[&str]) {
    if let Some(line) = reuse_message(fresh) {
        eprintln!("{line}");
    }
}

fn reuse_message(fresh: &[&str]) -> Option<String> {
    (!fresh.is_empty()).then(|| {
        format!(
            "Reusing {} coverage from crapper's last run.",
            fresh.join(", ")
        )
    })
}

fn rust_coverage(root: &Path, files: &[PathBuf], records: &mut Records) -> Result<(), i32> {
    let rust_files: Vec<PathBuf> = files
        .iter()
        .filter(|file| language_of(file) == Some(Language::Rust))
        .cloned()
        .collect();
    if rust_files.is_empty() {
        return Ok(());
    }
    if quality_core::process::which("cargo-llvm-cov").is_none() {
        eprintln!("cargo-llvm-cov is required; mutation does not install tools.");
        return Err(2);
    }
    let jobs: Vec<(PathBuf, String, PathBuf)> =
        modules_with(&rust_files, Language::Rust, "Cargo.toml", root)
            .into_iter()
            .map(|module| {
                let report = quality_core::runner::coverage_report(root, &module, "rust");
                let relative = report.strip_prefix(root).unwrap_or(&report).to_path_buf();
                let command = if cfg!(windows) {
                    let parent = relative_from(&module, report.parent().unwrap())
                        .unwrap_or_else(|| report.parent().unwrap().to_path_buf());
                    let report = relative_from(&module, &report).unwrap_or_else(|| report.clone());
                    format!(
                        "mkdir \"{}\" 2>nul & cargo llvm-cov --lcov --output-path \"{}\"",
                        parent.display(),
                        report.display()
                    )
                } else {
                    format!(
                        "mkdir -p {}\ncargo llvm-cov --lcov --output-path {}",
                        quote(report.parent().unwrap()),
                        quote(&report)
                    )
                };
                (module, command, relative)
            })
            .collect();
    for (cwd, command, class) in jobs {
        let view = View::new(root).map_err(|error| {
            eprintln!("{error}");
            2
        })?;
        let result =
            view.run(root, &cwd, &command, None, None)
                .map_err(|failure| match failure {
                    Failure::Interrupted => 2,
                    Failure::Message(error) | Failure::Unavailable(error) => {
                        eprintln!("Isolation unavailable: {error}");
                        1
                    }
                })?;
        eprint!("{}", result.output);
        if result.code != 0 {
            eprintln!("Coverage command exited {}.", result.code);
            return Err(2);
        }
        let report = isolation::report_path(&view, &class);
        let text = fs::read_to_string(report).map_err(|error| {
            eprintln!("Coverage report unavailable: {error}");
            2
        })?;
        records.update(parse_lcov(&text));
    }
    Ok(())
}

fn view_step(view: &View, root: &Path, cwd: &Path, script: &str) -> Result<(i32, String), i32> {
    view.run(root, cwd, script, None, None)
        .map_err(|failure| match failure {
            Failure::Interrupted => 2,
            Failure::Message(error) | Failure::Unavailable(error) => {
                eprintln!("Isolation unavailable: {error}");
                1
            }
        })
        .inspect(|result| eprint!("{}", result.output))
        .map(|result| (result.code, result.output))
}

fn merge_report(records: &mut Records, view: &View, report: &Path, package: &Path, anchor: bool) {
    let path = isolation::report_path(view, report);
    let Ok(text) = fs::read_to_string(&path) else {
        return;
    };
    let text = if anchor {
        quality_core::runners::typescript::anchor_text(&text, package)
    } else {
        text
    };
    records.update(parse_lcov(&text));
}

fn python_coverage(root: &Path, files: &[PathBuf], records: &mut Records) -> Result<(), i32> {
    for package in python::coverage_roots(root, files) {
        let coverage = python::coverage(root, &package, files);
        let view = View::new(root).map_err(|error| {
            eprintln!("{error}");
            1
        })?;
        view_step(&view, root, &package, &coverage.script)?;
        merge_report(records, &view, &coverage.report, &package, true);
    }
    Ok(())
}

fn typescript_coverage(root: &Path, files: &[PathBuf], records: &mut Records) -> Result<(), i32> {
    for package in typescript::coverage_roots(root, files) {
        let Some(coverage) = typescript::coverage(root, &package, files) else {
            eprintln!(
                "No package.json test script in {}; skipping TypeScript coverage.",
                package.display()
            );
            continue;
        };
        let view = View::new(root).map_err(|error| {
            eprintln!("{error}");
            1
        })?;
        view_step(&view, root, &package, &coverage.script)?;
        merge_report(records, &view, &coverage.report, &package, !coverage.custom);
    }
    Ok(())
}

fn record_lines(records: &Records, root: &Path, file: &str) -> Option<BTreeSet<usize>> {
    let absolute = quality_core::paths::posix(&root.join(file));
    let candidates = [file, absolute.as_str()];
    for candidate in candidates {
        for (source, lines) in records.iter() {
            if quality_core::coverage::normalize_path(source) == candidate {
                return Some(hits(lines));
            }
        }
    }
    for (source, lines) in records.iter() {
        let key = quality_core::coverage::normalize_path(source);
        if key.ends_with(&format!("/{file}")) || file.ends_with(&format!("/{key}")) {
            return Some(hits(lines));
        }
    }
    None
}

fn hits(lines: &quality_core::coverage::Lines) -> BTreeSet<usize> {
    lines
        .iter()
        .filter(|(_, (covered, _))| *covered > 0)
        .map(|(number, _)| *number as usize)
        .collect()
}

fn candidates(root: &Path, key: &str) -> Vec<String> {
    let absolute = quality_core::paths::posix(&quality_core::paths::resolve(&root.join(key)));
    let mut found = vec![quality_core::coverage::normalize_path(key)];
    let absolute = quality_core::coverage::normalize_path(&absolute);
    if !found.contains(&absolute) {
        found.push(absolute);
    }
    found
}

fn suffix_hit(key: &str, candidates: &[String]) -> bool {
    candidates.iter().any(|candidate| {
        quality_core::coverage::report_suffix_match(key, candidate)
            || quality_core::coverage::report_suffix_match(candidate, key)
    })
}

fn lookup<'r>(
    records: &'r Records,
    candidates: &[String],
) -> Option<&'r quality_core::coverage::Lines> {
    if records.is_empty() {
        return None;
    }
    for candidate in candidates {
        for (source, lines) in records.iter() {
            if quality_core::coverage::normalize_path(source) == *candidate {
                return Some(lines);
            }
        }
    }
    records
        .iter()
        .find(|(source, _)| suffix_hit(source, candidates))
        .map(|(_, lines)| lines)
}

fn collect_custom_native(
    root: &Path,
    files: &[PathBuf],
    coverage: &mut Coverage,
    view: &View,
) -> Result<(), i32> {
    if !files.iter().any(|file| {
        matches!(
            language_of(file),
            Some(Language::Go | Language::Java | Language::Clojure)
        )
    }) {
        return Ok(());
    }
    let base = isolation::report_path(view, Path::new(""));
    let lower = quality_core::paths::resolve(root);
    let tree = isolation::report_tree(&base, &lower);
    coverage.java = Some(quality_core::native_coverage::jacoco_lines_tree(tree));
    let mut native = if files
        .iter()
        .any(|file| matches!(language_of(file), Some(Language::Go | Language::Clojure)))
    {
        quality_core::native_coverage::NativeReports::load_tree(tree).map_err(|error| {
            eprintln!("{error}");
            2
        })?
    } else {
        Default::default()
    };
    native.rebase(&base, root);
    coverage.native = Some(native);
    for (language, marker) in [(Language::Go, "go.mod"), (Language::Java, "pom.xml")] {
        for module in modules_with(files, language, marker, root) {
            let local = relative(root, &module);
            let (native, java) = if language == Language::Go {
                let Some(profile) = [
                    "target/coverage/go/coverage.out",
                    "target/coverage/coverage.out",
                    "coverage.out",
                ]
                .into_iter()
                .find_map(|path| tree.file(&local.join(path))) else {
                    continue;
                };
                let mut native = quality_core::native_coverage::NativeReports::go_report(&profile)
                    .map_err(|error| {
                        eprintln!("{error}");
                        2
                    })?;
                native.rebase(&base, root);
                (native, Vec::new())
            } else {
                let Some(report) = tree.file(&local.join("target/site/jacoco/jacoco.xml")) else {
                    continue;
                };
                (
                    Default::default(),
                    quality_core::native_coverage::jacoco_report(&report),
                )
            };
            coverage.modules.push(ModuleCoverage {
                root: module,
                language,
                native,
                java,
            });
        }
    }
    Ok(())
}

fn merge_root_native(coverage: &mut Coverage, view: &View) -> Result<(), i32> {
    let base = isolation::report_path(view, Path::new(""));
    let mut reports =
        quality_core::native_coverage::NativeReports::load(&base).map_err(|error| {
            eprintln!("{error}");
            2
        })?;
    reports.invalidate(Language::Go);
    coverage
        .native
        .get_or_insert_with(Default::default)
        .extend(reports);
    Ok(())
}

fn collect_native(
    root: &Path,
    files: &[PathBuf],
    regenerate: Option<&[PathBuf]>,
    coverage: &mut Coverage,
) -> Result<(), i32> {
    if !files.iter().any(|file| {
        matches!(
            language_of(file),
            Some(Language::Go | Language::Java | Language::Clojure)
        )
    }) {
        return Ok(());
    }
    coverage.java = Some(quality_core::native_coverage::jacoco_lines(root));
    coverage.native = Some(
        if files
            .iter()
            .any(|file| matches!(language_of(file), Some(Language::Go | Language::Clojure)))
        {
            quality_core::native_coverage::NativeReports::load(root).map_err(|error| {
                eprintln!("{error}");
                2
            })?
        } else {
            quality_core::native_coverage::NativeReports::default()
        },
    );
    let Some(stale) = regenerate else {
        return Ok(());
    };
    let languages: BTreeSet<Language> = stale.iter().filter_map(|file| language_of(file)).collect();
    for language in &languages {
        if let Some(reports) = &mut coverage.native {
            reports.invalidate(*language);
        }
        if *language == Language::Java {
            coverage.java = Some(Vec::new());
        }
    }
    let native_files: Vec<PathBuf> = files
        .iter()
        .filter(|file| language_of(file).is_some_and(|language| languages.contains(&language)))
        .cloned()
        .collect();
    go_coverage(root, &native_files, coverage)?;
    java_coverage(root, &native_files, coverage)?;
    if languages.contains(&Language::Clojure) {
        clojure_coverage(root, coverage)?;
    }
    Ok(())
}

fn merge_module_native(
    coverage: &mut Coverage,
    view: &View,
    root: &Path,
    module: &Path,
    language: Language,
) -> Result<(), i32> {
    let base = isolation::report_path(view, Path::new(""));
    let mut native = Default::default();
    let mut java = Vec::new();
    match language {
        Language::Go => {
            let report = isolation::report_path(
                view,
                &relative(root, &module.join("target/coverage/go/coverage.out")),
            );
            if !report.is_file() {
                return Ok(());
            }
            native = quality_core::native_coverage::NativeReports::go_report(&report).map_err(
                |error| {
                    eprintln!("{error}");
                    2
                },
            )?;
            native.rebase(&base, root);
        }
        Language::Java => {
            java = quality_core::native_coverage::jacoco_report(&isolation::report_path(
                view,
                &relative(root, &module.join("target/site/jacoco/jacoco.xml")),
            ));
        }
        _ => {}
    }
    coverage.modules.push(ModuleCoverage {
        root: module.to_path_buf(),
        language,
        native,
        java,
    });
    Ok(())
}

fn go_coverage(root: &Path, files: &[PathBuf], coverage: &mut Coverage) -> Result<(), i32> {
    if !files
        .iter()
        .any(|file| language_of(file) == Some(Language::Go))
    {
        return Ok(());
    }
    let modules = quality_core::runner::modules_with(files, Language::Go, "go.mod", root);
    if modules.is_empty() {
        eprintln!("No go.mod; skipping Go coverage.");
        return Ok(());
    }
    for module in modules {
        let view = View::new(root).map_err(|error| {
            eprintln!("Cannot create a mutation view: {error}");
            1
        })?;
        let result = view_step(&view, root, &module, &golang::coverage_script())?;
        let report = module.join("target/coverage/go/coverage.out");
        if result.0 != 0 {
            eprintln!(
                "Go coverage exited {} in {}. Go coverage will be N/A.",
                result.0,
                module.display()
            );
            continue;
        }
        let generated = isolation::report_path(&view, &relative(root, &report));
        if !generated.is_file() {
            eprintln!(
                "Go coverage wrote no {}. Go coverage will be N/A.",
                report.display()
            );
            continue;
        }
        merge_module_native(coverage, &view, root, &module, Language::Go)?;
    }
    Ok(())
}

fn java_coverage(root: &Path, files: &[PathBuf], coverage: &mut Coverage) -> Result<(), i32> {
    if !files
        .iter()
        .any(|file| language_of(file) == Some(Language::Java))
    {
        return Ok(());
    }
    let modules = quality_core::runner::modules_with(files, Language::Java, "pom.xml", root);
    if modules.is_empty() {
        eprintln!("No pom.xml; skipping Java coverage.");
        return Ok(());
    }
    let script = if cfg!(windows) {
        format!(
            "rmdir /s /q target\\site\\jacoco 2>nul & del /f /q target\\jacoco.exec 2>nul & {}",
            quality_core::runner::JACOCO_MAVEN.join(" ")
        )
    } else {
        format!(
            "rm -rf target/site/jacoco target/jacoco.exec\n{}",
            quality_core::runner::JACOCO_MAVEN.join(" ")
        )
    };
    for module in modules {
        let view = View::new(root).map_err(|error| {
            eprintln!("Cannot create a mutation view: {error}");
            1
        })?;
        let result = view_step(&view, root, &module, &script)?;
        let report = module.join("target/site/jacoco/jacoco.xml");
        if result.0 != 0 {
            eprintln!(
                "Java coverage exited {} in {}. Java coverage will be N/A.",
                result.0,
                module.display()
            );
            continue;
        }
        if !isolation::report_path(&view, &relative(root, &report)).is_file() {
            eprintln!(
                "Java coverage wrote no {}. Java coverage will be N/A.",
                report.display()
            );
        }
        merge_module_native(coverage, &view, root, &module, Language::Java)?;
    }
    Ok(())
}

fn clojure_coverage(root: &Path, coverage: &mut Coverage) -> Result<(), i32> {
    if !root.join("deps.edn").is_file() && !root.join("bb.edn").is_file() {
        eprintln!("No deps.edn or bb.edn; skipping Clojure coverage.");
        return Ok(());
    }
    let view = View::new(root).map_err(|error| {
        eprintln!("Cannot create a mutation view: {error}");
        1
    })?;
    let script: String = if cfg!(windows) {
        "clj -M:cov --lcov || (echo clj -M:cov --lcov failed; retrying without --lcov. 1>&2 & clj -M:cov) || (echo Clojure coverage exited non-zero. Clojure coverage will be N/A. 1>&2) & exit /b 0".into()
    } else {
        "clj -M:cov --lcov\ncode=$?\nif [ $code -ne 0 ]; then echo 'clj -M:cov --lcov failed; retrying without --lcov.' >&2; clj -M:cov; code=$?; fi\nif [ $code -ne 0 ]; then echo \"Clojure coverage exited $code. Clojure coverage will be N/A.\" >&2; fi\nexit 0".into()
    };
    let cleanup = if cfg!(windows) {
        "(for /d %D in (target\\coverage\\*) do @if not \"%~nxD\"==\"go\" if not \"%~nxD\"==\"java\" if not \"%~nxD\"==\"rust\" if not \"%~nxD\"==\"python\" if not \"%~nxD\"==\"typescript\" if not \"%~nxD\"==\"lua\" rmdir /s /q \"%D\") & (for %F in (target\\coverage\\*) do @if not \"%~nxF\"==\"crapper-stamp.json\" del /f /q \"%F\" 2>nul) & "
    } else {
        "for entry in target/coverage/* target/coverage/.[!.]* target/coverage/..?*; do\n  if [ ! -e \"$entry\" ] && [ ! -L \"$entry\" ]; then continue; fi\n  case \"${entry##*/}\" in typescript|rust|go|python|lua|crapper-stamp.json) ;; *) rm -rf -- \"$entry\" || exit 1;; esac\ndone\n"
    };
    view_step(&view, root, root, &format!("{cleanup}{script}"))?;
    merge_root_native(coverage, &view)?;
    Ok(())
}

fn relative(root: &Path, path: &Path) -> PathBuf {
    path.strip_prefix(quality_core::paths::resolve(root))
        .unwrap_or(path)
        .to_path_buf()
}

fn covered_lines(
    coverage: &Coverage,
    root: &Path,
    file: &Path,
    key: &str,
) -> Option<BTreeSet<usize>> {
    let language = language_of(file);
    if language == Some(Language::Lua)
        && let Some(index) = coverage.indexes.get(&lua_module(root, file))
    {
        return index.hits(file).cloned();
    }
    let scoped = coverage
        .modules
        .iter()
        .filter(|scope| Some(scope.language) == language && file.starts_with(&scope.root))
        .max_by_key(|scope| scope.root.components().count());
    if let Some(scope) = scoped {
        let local = quality_core::paths::posix(&relative(&scope.root, file));
        let names = candidates(&scope.root, &local);
        let found = if language == Some(Language::Go) {
            names
                .last()
                .and_then(|absolute| scope.native.go_lines_exact(absolute))
                .or_else(|| scope.native.go_lines_exact(&local))
                .or_else(|| scope.native.go_lines_exact(key))
                .or_else(|| {
                    names
                        .last()
                        .and_then(|absolute| scope.native.go_lines(absolute))
                })
        } else {
            scope
                .java
                .iter()
                .find(|(report, _)| names.contains(report))
                .or_else(|| {
                    scope
                        .java
                        .iter()
                        .find(|(report, _)| suffix_hit(report, &names))
                })
                .map(|(_, lines)| lines.clone())
        };
        return found;
    }
    let candidates = candidates(root, key);
    match language {
        Some(Language::Java) => {
            let index = coverage.java.as_ref()?;
            index
                .iter()
                .find(|(report, _)| candidates.contains(report))
                .or_else(|| {
                    index
                        .iter()
                        .find(|(report, _)| suffix_hit(report, &candidates))
                })
                .map(|(_, lines)| lines.clone())
        }
        Some(Language::Go) => coverage.native.as_ref()?.go_lines(candidates.last()?),
        Some(Language::Clojure) => {
            let native = coverage.native.as_ref();
            if let Some(lines) = native.and_then(|reports| lookup(reports.forms(), &candidates)) {
                return Some(hits(lines));
            }
            record_lines(&coverage.records, root, key).or_else(|| {
                native.and_then(|reports| lookup(reports.lcov(), &candidates).map(hits))
            })
        }
        _ => record_lines(&coverage.records, root, key),
    }
}

fn reusable(root: &Path, item: &Prepared) -> bool {
    let history = metrics::load_history(root, &item.key);
    !item.sites.is_empty()
        && metrics::unchanged(&item.forms, &history)
        && item
            .decisions
            .values()
            .all(|decision| decision.action != "executed")
}

fn backups_hold_files(directory: &Path) -> bool {
    let Ok(entries) = fs::read_dir(directory) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => backups_hold_files(&path),
            _ => path.is_file(),
        }
    })
}

pub fn check_backups(root: &Path) -> Result<(), String> {
    let base = root.join("target").join("mutator-backup");
    if base.is_dir() && backups_hold_files(&base) {
        return Err(format!(
            "Found backups from an older mutator under {}. Stopping before any test runs; the sources and backups were left untouched. Compare them, then remove the directory.",
            base.display()
        ));
    }
    Ok(())
}

fn decide(item: &mut Prepared, lines: Option<&BTreeSet<usize>>, root: &Path, options: &Options) {
    let ignore = options.flag("--no-coverage");
    item.covered = item
        .sites
        .iter()
        .map(|site| {
            (
                site.mutation_id.clone(),
                ignore || lines.is_some_and(|lines| lines.contains(&site.line)),
            )
        })
        .collect();
    let history = metrics::load_history(root, &item.key);
    item.decisions = metrics::decide(
        &item.sites,
        &item.covered,
        &history,
        &item.forms,
        DecideContext {
            mutate_all: options.flag("--mutate-all"),
            lines: options.lines.as_ref(),
            test_input: item.test_input.as_deref(),
            scope: item.test_input_scope.as_ref(),
        },
    );
    item.outcomes = metrics::carry_forward(
        &item.sites,
        &item.covered,
        &history,
        &item.forms,
        item.test_input.as_deref(),
        item.test_input_scope.as_ref(),
    );
}

pub fn prepare(
    root: &Path,
    options: &Options,
    files: &[PathBuf],
    timings: &mut Timings,
) -> Result<Vec<Prepared>, i32> {
    let scan_only = options.flag("--scan");
    let scope = options.test_input_scope();
    let mut digest_cache: BTreeMap<String, Result<String, String>> = BTreeMap::new();
    let mut prepared = Vec::new();
    for file in files {
        let raw = fs::read(file).map_err(|error| {
            eprintln!("Cannot read {}: {error}", file.display());
            2
        })?;
        let source = read_source(file).map_err(|_| 2)?;
        let key = metrics::source_key(file, root).map_err(|_| 2)?;
        let (sites, forms) = sites::discover(&source, file, root, &key).map_err(|error| {
            eprintln!(
                "Cannot discover mutation sites in {}: {error}",
                file.display()
            );
            1
        })?;
        let history = metrics::load_history(root, &key);
        let (test_input, test_input_scope) = if scan_only {
            (None, None)
        } else {
            let (command, directory) = plan(root, options, file);
            let digest_key = format!("{} @ {}", command.display(), directory.display());
            let cached = digest_cache.entry(digest_key.clone()).or_insert_with(|| {
                metrics::test_input_digest_with(root, &digest_key, &scope)
                    .map_err(|error| error.to_string())
            });
            match cached {
                Ok(digest) => (Some(digest.clone()), Some(scope.clone())),
                Err(error) => {
                    eprintln!(
                        "Cannot hash test inputs for {} (survived reuse disabled): {error}",
                        file.display()
                    );
                    (None, None)
                }
            }
        };
        let covered = sites
            .iter()
            .map(|site| (site.mutation_id.clone(), true))
            .collect();
        let decisions = metrics::decide(
            &sites,
            &covered,
            &history,
            &forms,
            DecideContext {
                mutate_all: options.flag("--mutate-all"),
                lines: options.lines.as_ref(),
                test_input: test_input.as_deref(),
                scope: test_input_scope.as_ref(),
            },
        );
        prepared.push(Prepared {
            file: file.clone(),
            key,
            raw,
            source,
            sites,
            forms,
            decisions,
            outcomes: BTreeMap::new(),
            covered,
            test_input,
            test_input_scope,
            index: None,
        });
    }
    if options.flag("--scan") {
        return Ok(prepared);
    }
    if prepared.iter().all(|item| reusable(root, item)) {
        return Ok(prepared);
    }
    let coverage = if options.flag("--no-coverage") {
        Coverage::default()
    } else {
        let started = std::time::Instant::now();
        let coverage = coverage(root, options, files)?;
        timings.add("coverage", started.elapsed());
        let reuse = options.flag("--use-existing-coverage") || options.flag("--reuse-coverage");
        let needs_lcov = files
            .iter()
            .any(|file| language_of(file) != Some(Language::Lua));
        if reuse
            && needs_lcov
            && coverage.records.is_empty()
            && coverage.indexes.is_empty()
            && coverage.modules.is_empty()
            && coverage.native.is_none()
        {
            eprintln!(
                "--reuse-coverage found no coverage reports on disk. Run 'quality crap' in the same refresh, or pass --no-coverage."
            );
            return Err(2);
        }
        coverage
    };
    for item in &mut prepared {
        let lua = language_of(&item.file) == Some(Language::Lua);
        if lua {
            item.index = coverage.indexes.get(&lua_module(root, &item.file)).cloned();
        }
        let lines = if options.flag("--no-coverage") {
            None
        } else {
            covered_lines(&coverage, root, &item.file, &item.key)
        };
        if !options.flag("--no-coverage") && lines.is_none() {
            eprintln!(
                "No coverage data for {}; its sites are uncovered. Pass --no-coverage to run them anyway.",
                item.key
            );
        }
        decide(item, lines.as_ref(), root, options);
        let selected = item
            .decisions
            .values()
            .filter(|decision| decision.action == "executed")
            .count();
        if selected as i64 > options.mutation_warning {
            eprintln!(
                "WARNING: {selected} covered mutations selected in {}.",
                item.key
            );
        }
    }
    Ok(prepared)
}

fn baseline_exit(item: &Prepared, command: &Command, error: Failure) -> i32 {
    match error {
        Failure::Unavailable(message) => {
            eprintln!("{message}");
            1
        }
        Failure::Interrupted => 2,
        Failure::Message(tail) => failure(item, command, &tail),
    }
}

fn failure(item: &Prepared, command: &Command, tail: &str) -> i32 {
    let mut message = format!("Baseline failed for {}: {}", item.key, command.display());
    if !tail.is_empty() {
        message.push('\n');
        message.push_str(tail);
    }
    eprintln!("{message}");
    2
}

fn lua_plans(
    item: &Prepared,
    index: &Index,
    selected: &[Site],
    command: &Command,
    timeout: f64,
    factor: f64,
    pristine: &mut dyn FnMut(&Command) -> Result<f64, Failure>,
) -> (BTreeMap<String, (Command, f64)>, Command, f64) {
    let mut plans = BTreeMap::new();
    let mut subsets: BTreeMap<Vec<String>, Option<(Command, f64)>> = BTreeMap::new();
    let mut passed: BTreeMap<Vec<String>, f64> = BTreeMap::new();
    let mut union: BTreeSet<String> = BTreeSet::new();
    let mut full_suite = false;
    for site in selected {
        let specs = index.select(&item.file, site.line).unwrap_or_default();
        if !specs.is_empty() && !subsets.contains_key(&specs) {
            let selected_command = command.extend(&specs);
            let entry = match pristine(&selected_command) {
                Ok(seconds) => {
                    passed.insert(specs.clone(), seconds);
                    Some((
                        selected_command,
                        (index.seconds_for(&specs) * factor)
                            .max(seconds * factor)
                            .max(2.0),
                    ))
                }
                Err(_) => None,
            };
            subsets.insert(specs.clone(), entry);
        }
        match subsets.get(&specs) {
            Some(Some(plan)) => {
                union.extend(specs);
                plans.insert(site.mutation_id.clone(), plan.clone());
            }
            _ => {
                plans.insert(site.mutation_id.clone(), (command.clone(), timeout));
                full_suite = true;
            }
        }
    }
    if full_suite {
        return (plans, Command::Argv(index.command.clone()), timeout);
    }
    let specs: Vec<String> = union.into_iter().collect();
    let check_timeout = (index.seconds_for(&specs) * factor)
        .max(passed.values().sum::<f64>() * factor)
        .max(2.0);
    (plans, command.extend(&specs), check_timeout)
}

#[derive(Default)]
struct Published {
    changed: bool,
    survived: bool,
}

#[allow(clippy::too_many_arguments)]
fn pristine(
    workers: &Workers,
    #[cfg(windows)] lua_workers: Option<&crate::lua_worker::LuaWorkerPool>,
    root: &Path,
    timings: &mut Timings,
    baselines: &mut Baselines,
    command: &Command,
    cwd: &Path,
    build: bool,
    timeout: Option<Duration>,
) -> Result<f64, Failure> {
    let key = (command.clone(), cwd.to_path_buf());
    if !baselines.contains_key(&key) {
        let started = std::time::Instant::now();
        let check = workers.view(0);
        let result = (|| {
            if build {
                let built = execute(
                    &check,
                    root,
                    cwd,
                    &Command::Shell(crate::rust_suite::BUILD.into()),
                    None,
                    None,
                )?;
                if built.0 != 0 {
                    return Ok(built);
                }
            }
            #[cfg(windows)]
            if let Some(lua_workers) = lua_workers
                && crate::lua_worker::supports(command)
            {
                return lua_workers.run_slot(0, &check, root, cwd, command, None, timeout);
            }
            execute(&check, root, cwd, command, None, timeout)
        })();
        timings.add("baseline", started.elapsed());
        baselines.insert(key.clone(), result);
    }
    match baselines.get(&key) {
        Some(Ok((0, _, output)))
            if output
                .lines()
                .any(|line| line.starts_with("Ran 0 tests in ")) =>
        {
            Err(Failure::Message(
                output
                    .lines()
                    .rev()
                    .take(20)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<Vec<_>>()
                    .join("\n"),
            ))
        }
        Some(Ok((0, duration, _))) => Ok(duration.as_secs_f64()),
        Some(Ok((code, _, _))) => Err(Failure::Message(format!("exit {code}"))),
        Some(Err(Failure::Unavailable(error))) => Err(Failure::Unavailable(error.clone())),
        Some(Err(Failure::Message(error))) => Err(Failure::Message(error.clone())),
        Some(Err(Failure::Interrupted)) => Err(Failure::Interrupted),
        None => Err(Failure::Message("no pristine run".into())),
    }
}

fn selected_sites(item: &Prepared) -> Vec<Site> {
    item.sites
        .iter()
        .filter(|site| {
            item.decisions
                .get(&site.mutation_id)
                .is_some_and(|decision| decision.action == "executed")
        })
        .cloned()
        .collect()
}

fn executed_count(item: &Prepared) -> usize {
    item.decisions
        .values()
        .filter(|decision| decision.action == "executed")
        .count()
}

fn publish(
    root: &Path,
    options: &Options,
    clock: &(impl Fn() -> String + Sync),
    mut item: Prepared,
) -> Result<Published, Failure> {
    let changed = fs::read(&item.file).ok() != Some(item.raw.clone())
        || read_source(&item.file).ok() != Some(item.source.clone());
    if changed {
        eprintln!("Source changed during mutation: {}", item.key);
        return Ok(Published {
            changed: true,
            survived: false,
        });
    }
    if options.flag("--verbose") {
        for site in &item.sites {
            let decision = &item.decisions[&site.mutation_id];
            let result = item
                .outcomes
                .get(&site.mutation_id)
                .map_or("none", String::as_str);
            println!(
                "{}:{} {}/{} {} {} reason={} previous={} result={result} id={}",
                site.file,
                site.line,
                site.namespace,
                site.name,
                site.description(),
                decision.action,
                decision.reason,
                decision.previous,
                site.mutation_id
            );
        }
    }
    metrics::tally_forms(
        &mut item.forms,
        &item.sites,
        &item.covered,
        &item.outcomes,
        options.lines.as_ref(),
    );
    let survived = item.forms.iter().any(|form| form.survived > 0);
    let scope_tag = match (&item.test_input, &item.test_input_scope) {
        (Some(_), Some(scope)) => Some(scope.canonical()),
        _ => None,
    };
    if let Err(error) = metrics::write_results(
        root,
        PublishRequest {
            file_key: &item.key,
            forms: &item.forms,
            outcomes: &item.outcomes,
            test_input: item.test_input.as_deref(),
            test_input_scope: scope_tag.as_deref(),
            tested_at: &clock(),
            isolation: isolation::level(),
        },
    ) {
        return Err(Failure::Message(format!(
            "Cannot publish mutation snapshot: {error}"
        )));
    }
    println!(
        "{}: executed={} reused={}",
        item.key,
        executed_count(&item),
        item.decisions
            .values()
            .filter(|decision| decision.action == "reused")
            .count()
    );
    Ok(Published {
        changed: false,
        survived,
    })
}

fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct Job {
    key: String,
    file: PathBuf,
    source: String,
    command: Command,
    cwd: PathBuf,
    timeout: f64,
    sites: Vec<Site>,
}

#[derive(Default)]
struct Queued {
    changed: bool,
    survived: bool,
    failed: bool,
    unavailable: Option<String>,
}

#[allow(clippy::too_many_arguments)]
fn mutate_queued(
    root: &Path,
    options: &Options,
    files: Vec<Prepared>,
    workers: &Workers,
    #[cfg(windows)] lua_workers: Option<&crate::lua_worker::LuaWorkerPool>,
    baselines: &mut Baselines,
    clock: &(impl Fn() -> String + Sync),
    timings: &mut Timings,
) -> Queued {
    let mut jobs: Vec<Job> = Vec::new();
    let mut items: Vec<Option<Prepared>> = Vec::new();
    let mut result = Queued::default();
    for item in files {
        let (base, cwd) = plan(root, options, &item.file);
        let mut command = base;
        let mut run_cwd = cwd;
        if let Some(index) = &item.index {
            command = Command::Argv(index.command.clone());
            run_cwd = index.directory.clone();
            if index.fresh {
                baselines
                    .entry((command.clone(), index.directory.clone()))
                    .or_insert(Ok((
                        0,
                        Duration::from_secs_f64(index.seconds),
                        String::new(),
                    )));
            }
        }
        let seconds = match pristine(
            workers,
            #[cfg(windows)]
            lua_workers,
            root,
            timings,
            baselines,
            &command,
            &run_cwd,
            false,
            None,
        ) {
            Ok(seconds) => seconds,
            Err(Failure::Unavailable(message)) => {
                result.unavailable.get_or_insert(message);
                continue;
            }
            Err(Failure::Interrupted) => {
                result.failed = true;
                continue;
            }
            Err(Failure::Message(tail)) => {
                result.failed = true;
                failure(&item, &command, &tail);
                continue;
            }
        };
        let timeout = (seconds * options.timeout_factor).max(2.0);
        let mut selected = selected_sites(&item);
        lua::survivors_first(&mut selected, &item.outcomes);
        let mut tail = vec!["--no-keep-going".to_string()];
        if let Some(index) = &item.index {
            let lines: Vec<usize> = selected.iter().map(|site| site.line).collect();
            tail.extend(index.covering_first(&item.file, &lines));
        }
        let command = command.extend(&tail);
        jobs.push(Job {
            key: item.key.clone(),
            file: item.file.clone(),
            source: item.source.clone(),
            command,
            cwd: run_cwd,
            timeout,
            sites: selected,
        });
        items.push(Some(item));
    }
    if jobs.is_empty() {
        return result;
    }
    let total: usize = jobs.iter().map(|job| job.sites.len()).sum();
    let count = workers::worker_count(total, options.max_workers).clamp(1, workers.len());
    let order: Vec<&[Site]> = jobs.iter().map(|job| job.sites.as_slice()).collect();
    let lookup: BTreeMap<&str, usize> = jobs
        .iter()
        .enumerate()
        .map(|(index, job)| (job.key.as_str(), index))
        .collect();
    let flags = std::sync::Mutex::new(Queued::default());
    let items = std::sync::Mutex::new(items);
    let run = crate::queue::run_queue(
        count,
        &order,
        |slot, site| {
            let job = &jobs[lookup[site.file.as_str()]];
            let mutated = sites::apply_site(&job.source, site);
            let view = workers.view(slot);
            #[cfg(windows)]
            if let Some(lua_workers) = lua_workers {
                return lua_workers
                    .run_slot(
                        slot,
                        &view,
                        root,
                        &job.cwd,
                        &job.command,
                        Some((&job.file, &mutated)),
                        Some(Duration::from_secs_f64(job.timeout)),
                    )
                    .map(|(code, _, _)| code != 0);
            }
            execute(
                &view,
                root,
                &job.cwd,
                &job.command,
                Some((&job.file, &mutated)),
                Some(Duration::from_secs_f64(job.timeout)),
            )
            .map(|(code, _, _)| code != 0)
        },
        |index, outcomes| {
            let item = lock(&items)[index]
                .take()
                .expect("a queued file publishes once");
            let mut item = item;
            item.outcomes.extend(
                outcomes
                    .iter()
                    .map(|(id, outcome)| (id.clone(), outcome.clone())),
            );
            let published = publish(root, options, clock, item)?;
            let mut flags = lock(&flags);
            flags.changed |= published.changed;
            flags.survived |= published.survived;
            Ok(())
        },
    );
    {
        let flags = lock(&flags);
        result.changed |= flags.changed;
        result.survived |= flags.survived;
    }
    match run {
        Ok(()) => {
            if interrupts::pending().is_some() {
                result.failed = true;
            }
        }
        Err(Failure::Interrupted) => result.failed = true,
        Err(Failure::Unavailable(error)) => {
            eprintln!("{error}");
            result.unavailable.get_or_insert(error);
        }
        Err(Failure::Message(error)) => {
            eprintln!("{error}");
            result.failed = true;
        }
    }
    result
}

pub fn mutate(
    root: &Path,
    options: &Options,
    prepared: Vec<Prepared>,
    clock: impl Fn() -> String + Sync,
    timings: &mut Timings,
) -> i32 {
    if options.flag("--scan") {
        for item in prepared {
            let sites: Vec<&Site> = item
                .sites
                .iter()
                .filter(|site| {
                    options
                        .lines
                        .as_ref()
                        .is_none_or(|lines| lines.contains(&site.file, site.line))
                })
                .collect();
            println!("Scan: {} mutation sites in {}", sites.len(), item.key);
            let history = metrics::load_history(root, &item.key);
            let changed = item.forms.iter().any(|form| {
                history
                    .forms
                    .get(&(form.namespace.clone(), form.id.clone()))
                    .is_some_and(|prior| prior.digest != form.digest)
            });
            for site in &sites {
                let mark = if history
                    .forms
                    .get(&(site.namespace.clone(), site.form_id.clone()))
                    .is_some_and(|prior| {
                        item.forms
                            .iter()
                            .find(|form| {
                                form.namespace == site.namespace && form.id == site.form_id
                            })
                            .is_some_and(|form| form.digest != prior.digest)
                    }) {
                    "*"
                } else {
                    " "
                };
                let coverage = if item.covered.get(&site.mutation_id) == Some(&false) {
                    " uncovered"
                } else {
                    ""
                };
                println!(
                    "{mark} {}:{} {}{}  [{}]",
                    site.file,
                    site.line,
                    site.description(),
                    coverage,
                    site.form_id
                );
            }
            if changed {
                println!("* marks a function whose text changed since the last snapshot.");
            }
            println!();
        }
        return 0;
    }
    if prepared.iter().all(|item| reusable(root, item)) {
        println!("No mutations selected; keeping the previous snapshots.");
        return 0;
    }
    let shares_queue = |item: &Prepared| {
        crate::shares_queue(
            &item.file,
            options.value("--test-command"),
            options.flag("--select-specs"),
        )
    };
    let mut no_sites = Vec::new();
    let mut queue = Vec::new();
    let mut single = Vec::new();
    let mut queued_sites = 0;
    let mut single_sites = 0;
    for item in prepared {
        let count = executed_count(&item);
        if count == 0 {
            no_sites.push(item);
        } else if shares_queue(&item) {
            queued_sites += count;
            queue.push(item);
        } else {
            single_sites = single_sites.max(count);
            single.push(item);
        }
    }
    let limit = workers::worker_count(usize::MAX, options.max_workers);
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut pool_size = limit.min(queued_sites.max(single_sites));
    #[cfg(windows)]
    if options.max_workers.is_none()
        && options.value("--test-command").is_none()
        && !crate::lua_worker::persistent_disabled()
        && pool_size > 1
        && queue
            .iter()
            .chain(single.iter())
            .all(|item| language_of(&item.file) == Some(Language::Lua))
    {
        // Persistent Lua workers execute pruned mutants in a few milliseconds;
        // spawning more slots than work amortizes wastes NTFS copy/teardown
        // and Lua boot time.
        let total_lua_sites = queued_sites + single.iter().map(executed_count).sum::<usize>();
        let auto_cap = total_lua_sites.div_ceil(24).clamp(1, 6);
        pool_size = pool_size.min(auto_cap);
    }
    let pool = if pool_size == 0 {
        None
    } else {
        match Workers::new(root, pool_size) {
            Ok(pool) => Some(pool),
            Err(error) => {
                eprintln!("{error}");
                return 2;
            }
        }
    };
    // Declared after `pool` so persistent Lua workers kill and drain their
    // child jobs before `Workers`'s scratch root removes the worker directories.
    #[cfg(windows)]
    let lua_workers = pool.as_ref().map(crate::lua_worker::LuaWorkerPool::new);
    let mut baselines = Baselines::new();
    let mut changed_any = false;
    let mut survived_any = false;
    for item in no_sites {
        match publish(root, options, &clock, item) {
            Ok(published) => {
                changed_any |= published.changed;
                survived_any |= published.survived;
            }
            Err(Failure::Interrupted) => return 2,
            Err(Failure::Unavailable(error)) => {
                eprintln!("{error}");
                return 1;
            }
            Err(Failure::Message(error)) => {
                eprintln!("{error}");
                return 2;
            }
        }
    }
    let queued = if queue.is_empty() {
        None
    } else {
        let workers = pool.as_ref().expect("selected queued sites need workers");
        Some(mutate_queued(
            root,
            options,
            queue,
            workers,
            #[cfg(windows)]
            lua_workers.as_ref(),
            &mut baselines,
            &clock,
            timings,
        ))
    };
    if let Some(queued) = &queued {
        changed_any |= queued.changed;
        survived_any |= queued.survived;
    }
    for mut item in single {
        let (command, cwd) = plan(root, options, &item.file);
        let mut selected = selected_sites(&item);
        if !selected.is_empty() {
            if interrupts::pending().is_some() {
                return 2;
            }
            let workers = pool.as_ref().expect("a selected site needs a worker");
            let standard_lua = language_of(&item.file) == Some(Language::Lua)
                && options.value("--test-command").is_none();
            #[cfg(windows)]
            let item_lua_workers = standard_lua.then_some(lua_workers.as_ref()).flatten();
            let mut command = command;
            if standard_lua && let Some(index) = &item.index {
                command = Command::Argv(index.command.clone());
                if index.fresh {
                    baselines
                        .entry((command.clone(), index.directory.clone()))
                        .or_insert(Ok((
                            0,
                            Duration::from_secs_f64(index.seconds),
                            String::new(),
                        )));
                }
            }
            let run_cwd = if standard_lua {
                item.index
                    .as_ref()
                    .map_or_else(|| cwd.clone(), |index| index.directory.clone())
            } else {
                cwd.clone()
            };
            let mut baseline = |command: &Command,
                                build: bool,
                                timeout: Option<Duration>|
             -> Result<f64, Failure> {
                pristine(
                    workers,
                    #[cfg(windows)]
                    item_lua_workers,
                    root,
                    timings,
                    &mut baselines,
                    command,
                    &run_cwd,
                    build,
                    timeout,
                )
            };
            let build = !standard_lua && command.is_cargo_test();
            let seconds = match baseline(&command, build, None) {
                Ok(seconds) => seconds,
                Err(error) => return baseline_exit(&item, &command, error),
            };
            let timeout = (seconds * options.timeout_factor).max(2.0);
            let mut plans: Option<BTreeMap<String, (Command, f64)>> = None;
            let mut check_command = command.clone();
            let mut check_timeout = timeout;
            let mut confirmation: Option<(Command, f64)> = None;
            let mut run_command = command.clone();
            if standard_lua {
                lua::survivors_first(&mut selected, &item.outcomes);
                if options.flag("--select-specs")
                    && let Some(index) = &item.index
                {
                    run_command = command.extend(&["--no-keep-going".to_string()]);
                    let (found, check, check_seconds) = lua_plans(
                        &item,
                        index,
                        &selected,
                        &run_command,
                        timeout,
                        options.timeout_factor,
                        &mut |plan: &Command| baseline(plan, false, None),
                    );
                    plans = Some(found);
                    check_command = check;
                    check_timeout = check_seconds;
                    confirmation = Some((run_command.clone(), timeout));
                } else {
                    let mut tail = vec!["--no-keep-going".to_string()];
                    if let Some(index) = &item.index {
                        let lines: Vec<usize> = selected.iter().map(|site| site.line).collect();
                        tail.extend(index.covering_first(&item.file, &lines));
                    }
                    run_command = command.extend(&tail);
                }
            }
            if let Err(error) = baseline(
                &check_command,
                false,
                Some(Duration::from_secs_f64(check_timeout)),
            ) {
                return baseline_exit(&item, &check_command, error);
            }
            let count = workers::worker_count(selected.len(), options.max_workers);
            let source = &item.source;
            let file = &item.file;
            let run_in_view = |view: &View,
                               site_command: &Command,
                               mutated: &str,
                               site_timeout: f64|
             -> Result<i32, Failure> {
                #[cfg(windows)]
                if let Some(lua_workers) = item_lua_workers {
                    return lua_workers
                        .run_view(
                            view,
                            root,
                            &run_cwd,
                            site_command,
                            Some((file, mutated)),
                            Some(Duration::from_secs_f64(site_timeout)),
                        )
                        .map(|(code, _, _)| code);
                }
                execute(
                    view,
                    root,
                    &run_cwd,
                    site_command,
                    Some((file, mutated)),
                    Some(Duration::from_secs_f64(site_timeout)),
                )
                .map(|(code, _, _)| code)
            };
            let outcomes = workers.run_selected(count, &selected, |view, site| {
                let (site_command, site_timeout) = plans
                    .as_ref()
                    .and_then(|plans| plans.get(&site.mutation_id))
                    .cloned()
                    .unwrap_or_else(|| (run_command.clone(), timeout));
                let mutated = sites::apply_site(source, site);
                run_in_view(view, &site_command, &mutated, site_timeout)
            });
            let mut outcomes = match outcomes {
                Ok(outcomes) => outcomes,
                Err(Failure::Interrupted) => return 2,
                Err(Failure::Message(error)) => {
                    eprintln!("{error}");
                    return 2;
                }
                Err(Failure::Unavailable(error)) => {
                    eprintln!("{error}");
                    return 1;
                }
            };
            if let Some((full, full_timeout)) = confirmation {
                let survivors: Vec<Site> = selected
                    .iter()
                    .filter(|site| {
                        outcomes.get(&site.mutation_id).map(String::as_str) == Some("survived")
                            && plans
                                .as_ref()
                                .and_then(|plans| plans.get(&site.mutation_id))
                                .is_none_or(|(command, _)| command != &full)
                    })
                    .cloned()
                    .collect();
                if !survivors.is_empty() {
                    if let Err(error) =
                        baseline(&full, false, Some(Duration::from_secs_f64(full_timeout)))
                    {
                        return baseline_exit(&item, &full, error);
                    }
                    let confirm_count = workers::worker_count(survivors.len(), options.max_workers);
                    let confirmed =
                        workers.run_selected(confirm_count, &survivors, |view, site| {
                            let mutated = sites::apply_site(source, site);
                            run_in_view(view, &full, &mutated, full_timeout)
                        });
                    match confirmed {
                        Ok(confirmed) => outcomes.extend(confirmed),
                        Err(Failure::Interrupted) => return 2,
                        Err(Failure::Message(error)) => {
                            eprintln!("{error}");
                            return 2;
                        }
                        Err(Failure::Unavailable(error)) => {
                            eprintln!("{error}");
                            return 1;
                        }
                    }
                }
            }
            for (mutation_id, outcome) in outcomes {
                item.outcomes.insert(mutation_id, outcome);
            }
        }
        match publish(root, options, &clock, item) {
            Ok(published) => {
                changed_any |= published.changed;
                survived_any |= published.survived;
            }
            Err(Failure::Interrupted) => return 2,
            Err(Failure::Unavailable(error)) => {
                eprintln!("{error}");
                return 1;
            }
            Err(Failure::Message(error)) => {
                eprintln!("{error}");
                return 2;
            }
        }
    }
    if let Some(queued) = &queued
        && let Some(message) = &queued.unavailable
    {
        eprintln!("{message}");
        return 1;
    }
    if queued.is_some_and(|queued| queued.failed) {
        return 2;
    }
    if changed_any {
        4
    } else if survived_any {
        3
    } else {
        0
    }
}

#[cfg(test)]
mod rust_plan_tests {
    use super::*;

    fn repository_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("the workspace root")
            .to_path_buf()
    }

    #[test]
    fn a_rust_source_plans_the_fail_fast_nextest_suite() {
        let root = repository_root();
        let source = root.join("crates/scene/src/layout.rs");
        let (command, directory) = plan(&root, &Options::default(), &source);
        assert_eq!(Command::Shell(crate::rust_suite::command()), command);
        assert_eq!(root.join("crates/scene"), directory);
        assert!(command.is_cargo_test(), "the untimed build must still run");
    }

    #[test]
    fn an_explicit_test_command_still_wins() {
        let root = repository_root();
        let source = root.join("crates/scene/src/layout.rs");
        let mut options = Options::default();
        options
            .values
            .insert("--test-command".into(), "cargo test --lib".into());
        let (command, directory) = plan(&root, &options, &source);
        assert_eq!(Command::Shell("cargo test --lib".into()), command);
        assert_eq!(root, directory);
    }
}

#[cfg(test)]
#[path = "native_report_tests.rs"]
mod native_report_tests;
