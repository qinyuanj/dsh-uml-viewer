use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use crate::coverage::{CoverageBundle, read_fresh_lcov};
use crate::language::{Language, language_of};
use crate::paths::{home, posix, resolve};
use crate::process::{Program, run, which};

#[derive(Clone, Debug, PartialEq)]
pub struct CoverageError(pub String);

impl fmt::Display for CoverageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

fn warn(message: &str) {
    eprintln!("{message}");
}

pub fn run_shell(program: &Program, cwd: &Path) -> i32 {
    warn(&format!("+ ({}) {}", cwd.display(), program.display()));
    let mut resolved_args = Vec::new();
    if let Program::Argv(argv) = program
        && let Some(path) = argv.first().and_then(|program| which(program))
    {
        resolved_args.push(path.to_string_lossy().into_owned());
        resolved_args.extend(argv.iter().skip(1).cloned());
    }
    let program = if resolved_args.is_empty() {
        program
    } else {
        &Program::Argv(&resolved_args)
    };
    match run(program, cwd) {
        Ok(code) => code,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            match program {
                Program::Argv(argv) if which(&argv[0]).is_none() => warn(&format!(
                    "Coverage command failed to start: {} is not on PATH",
                    argv[0]
                )),
                _ => warn(&format!("Coverage command failed to start: {error}")),
            }
            127
        }
        Err(error) => {
            warn(&format!("Coverage command failed to start: {error}"));
            127
        }
    }
}

pub fn nearest(start: &Path, marker: &str, stop: &Path) -> Option<PathBuf> {
    let mut current = if start.is_dir() {
        start.to_path_buf()
    } else {
        start.parent()?.to_path_buf()
    };
    let stop = resolve(stop);
    loop {
        if current.join(marker).is_file() {
            return Some(current);
        }
        let parent = current.parent()?.to_path_buf();
        if current == stop || parent == current {
            return None;
        }
        current = parent;
    }
}

pub fn modules_with(
    files: &[PathBuf],
    language: Language,
    marker: &str,
    root: &Path,
) -> Vec<PathBuf> {
    let root = resolve(root);
    let found: BTreeSet<String> = files
        .iter()
        .filter(|file| language_of(file) == Some(language))
        .filter_map(|file| nearest(file, marker, &root))
        .map(|module| posix(&resolve(&module)))
        .collect();
    found.into_iter().map(PathBuf::from).collect()
}

pub fn coverage_report(root: &Path, module: &Path, language: &str) -> PathBuf {
    let root = resolve(root);
    let module = resolve(module);
    let base = root.join("target").join("coverage").join(language);
    match crate::paths::relative_posix(&module, &root) {
        Some(relative) if relative != "." => {
            base.join(relative.replace('/', "__")).join("lcov.info")
        }
        _ => base.join("lcov.info"),
    }
}

fn run_reported(argv: &[String], module: &Path, language: &str, report: &Path) -> bool {
    let code = run_shell(&Program::Argv(argv), module);
    if code != 0 {
        warn(&format!(
            "{language} coverage exited {code} in {}. {language} coverage will be N/A.",
            module.display()
        ));
        return false;
    }
    if !report.is_file() {
        warn(&format!(
            "{language} coverage wrote no {}. {language} coverage will be N/A.",
            report.display()
        ));
        return false;
    }
    true
}

fn strings(argv: &[&str]) -> Vec<String> {
    argv.iter().map(|arg| arg.to_string()).collect()
}

fn install_llvm_cov() -> bool {
    let home = home();
    if which("rustup").is_some()
        && run_shell(
            &Program::Argv(&strings(&[
                "rustup",
                "component",
                "add",
                "llvm-tools-preview",
            ])),
            &home,
        ) != 0
    {
        warn("rustup component add llvm-tools-preview failed.");
    }
    let code = run_shell(
        &Program::Argv(&strings(&[
            "cargo",
            "install",
            "cargo-llvm-cov",
            "--locked",
        ])),
        &home,
    );
    code == 0 && which("cargo-llvm-cov").is_some()
}

#[derive(Clone, Copy)]
enum RustTool {
    LlvmCov,
    Tarpaulin,
}

fn rust_tool() -> Option<RustTool> {
    if which("cargo-llvm-cov").is_some() {
        return Some(RustTool::LlvmCov);
    }
    if which("cargo-tarpaulin").is_some() {
        return Some(RustTool::Tarpaulin);
    }
    warn("Neither cargo-llvm-cov nor cargo-tarpaulin is installed. Installing cargo-llvm-cov.");
    if install_llvm_cov() {
        return Some(RustTool::LlvmCov);
    }
    warn("Rust coverage will be N/A.");
    None
}

fn remove_llvm_cov_profiles(workspace_or_module: &Path) {
    let dir = workspace_or_module.join("target").join("llvm-cov-target");
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| matches!(ext, "profraw" | "profdata"))
        {
            let _ = fs::remove_file(&path);
        }
    }
}

fn rust_command(tool: RustTool, report: &Path, packages: &[String]) -> Vec<String> {
    let report_text = report.display().to_string();
    match tool {
        RustTool::LlvmCov => {
            let mut argv = if which("cargo-nextest").is_some() {
                strings(&[
                    "cargo",
                    "llvm-cov",
                    "nextest",
                    "--no-clean",
                    "--no-tests=pass",
                    "--lcov",
                    "--output-path",
                    &report_text,
                ])
            } else {
                strings(&[
                    "cargo",
                    "llvm-cov",
                    "--no-clean",
                    "--lcov",
                    "--output-path",
                    &report_text,
                ])
            };
            for package in packages {
                argv.push("-p".to_string());
                argv.push(package.clone());
            }
            argv
        }
        RustTool::Tarpaulin => {
            let directory = report.parent().unwrap_or(report).display().to_string();
            strings(&[
                "cargo",
                "tarpaulin",
                "--out",
                "Lcov",
                "--output-dir",
                &directory,
            ])
        }
    }
}

fn manifest_has_workspace(manifest: &Path) -> bool {
    let Ok(text) = fs::read_to_string(manifest) else {
        return false;
    };
    text.lines().any(|line| {
        let trimmed = line.trim();
        trimmed == "[workspace]" || trimmed.starts_with("[workspace.")
    })
}

fn cargo_package_name(manifest: &Path) -> Option<String> {
    let text = fs::read_to_string(manifest).ok()?;
    let mut in_package = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') {
            in_package = trimmed == "[package]";
            continue;
        }
        if !in_package {
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            continue;
        };
        if key.trim() != "name" {
            continue;
        }
        let value = value.trim();
        let quote = value.chars().next()?;
        if quote != '"' && quote != '\'' {
            continue;
        }
        let rest = &value[1..];
        let end = rest.find(quote)?;
        return Some(rest[..end].to_string());
    }
    None
}

fn toml_string_array(text: &str, section: &str, key_name: &str) -> Vec<String> {
    let mut in_section = false;
    let mut collecting = false;
    let mut buffer = String::new();
    for line in text.lines() {
        let code = line.split('#').next().unwrap_or("").trim();
        if code.is_empty() {
            continue;
        }
        if !collecting && code.starts_with('[') {
            in_section = code == section;
            continue;
        }
        if !in_section {
            continue;
        }
        if !collecting {
            let Some((key, value)) = code.split_once('=') else {
                continue;
            };
            if key.trim() != key_name {
                continue;
            }
            let value = value.trim();
            if let Some(rest) = value.strip_prefix('[') {
                collecting = true;
                buffer.push_str(rest);
                if rest.contains(']') {
                    break;
                }
            }
        } else {
            buffer.push(' ');
            buffer.push_str(code);
            if code.contains(']') {
                break;
            }
        }
    }
    let body = buffer.split(']').next().unwrap_or("");
    let mut values = Vec::new();
    let mut chars = body.chars();
    while let Some(ch) = chars.next() {
        if ch == '"' || ch == '\'' {
            let mut item = String::new();
            for next in chars.by_ref() {
                if next == ch {
                    break;
                }
                item.push(next);
            }
            if !item.is_empty() {
                values.push(item);
            }
        }
    }
    values
}

fn matches_member_pattern(relative: &str, pattern: &str) -> bool {
    let pattern = pattern.trim_matches('/');
    let rel_parts: Vec<&str> = relative.split('/').collect();
    let pat_parts: Vec<&str> = pattern.split('/').collect();
    rel_parts.len() == pat_parts.len()
        && rel_parts
            .iter()
            .zip(pat_parts.iter())
            .all(|(part, pat)| crate::select::fnmatch(part, pat))
}

fn workspace_contains(workspace: &Path, module: &Path) -> bool {
    let Ok(text) = fs::read_to_string(workspace.join("Cargo.toml")) else {
        return false;
    };
    let Some(relative) = crate::paths::relative_posix(module, workspace) else {
        return false;
    };
    let members = toml_string_array(&text, "[workspace]", "members");
    let excluded = toml_string_array(&text, "[workspace]", "exclude");
    members
        .iter()
        .any(|pat| matches_member_pattern(&relative, pat))
        && !excluded
            .iter()
            .any(|pat| matches_member_pattern(&relative, pat))
}

fn enclosing_workspace(module: &Path, root: &Path) -> Option<PathBuf> {
    let module = resolve(module);
    if manifest_has_workspace(&module.join("Cargo.toml")) {
        return None;
    }
    let stop = resolve(root);
    let mut current = module.clone();
    let mut found = None;
    loop {
        if current != module {
            let manifest = current.join("Cargo.toml");
            if manifest.is_file()
                && manifest_has_workspace(&manifest)
                && workspace_contains(&current, &module)
            {
                found = Some(current.clone());
            }
        }
        if current == stop {
            break;
        }
        let Some(parent) = current.parent() else {
            break;
        };
        let parent = parent.to_path_buf();
        if parent == current {
            break;
        }
        current = parent;
    }
    found
}

fn cover_rust(root: &Path, files: &[PathBuf]) -> bool {
    let modules = modules_with(files, Language::Rust, "Cargo.toml", root);
    if modules.is_empty() {
        warn("No Cargo.toml; skipping Rust coverage.");
        return false;
    }
    let Some(tool) = rust_tool() else {
        return false;
    };
    let rust_reports = root.join("target").join("coverage").join("rust");
    let _ = fs::remove_dir_all(&rust_reports);

    if matches!(tool, RustTool::Tarpaulin) {
        let mut results = Vec::new();
        for module in modules {
            let report = coverage_report(root, &module, "rust");
            if let Some(parent) = report.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::remove_file(&report);
            results.push(run_reported(
                &rust_command(tool, &report, &[]),
                &module,
                "Rust",
                &report,
            ));
        }
        return results.into_iter().all(|ok| ok);
    }

    let mut workspaces: std::collections::BTreeMap<PathBuf, Vec<String>> =
        std::collections::BTreeMap::new();
    let mut standalone: Vec<PathBuf> = Vec::new();
    for module in modules {
        if let Some(workspace) = enclosing_workspace(&module, root)
            && let Some(package) = cargo_package_name(&module.join("Cargo.toml"))
        {
            workspaces.entry(workspace).or_default().push(package);
        } else {
            standalone.push(module);
        }
    }

    let mut results = Vec::new();
    for (workspace, mut packages) in workspaces {
        packages.sort();
        packages.dedup();
        remove_llvm_cov_profiles(&workspace);
        let report = coverage_report(root, &workspace, "rust");
        if let Some(parent) = report.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::remove_file(&report);
        results.push(run_reported(
            &rust_command(tool, &report, &packages),
            &workspace,
            "Rust",
            &report,
        ));
    }
    for module in standalone {
        remove_llvm_cov_profiles(&module);
        let report = coverage_report(root, &module, "rust");
        if let Some(parent) = report.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::remove_file(&report);
        results.push(run_reported(
            &rust_command(tool, &report, &[]),
            &module,
            "Rust",
            &report,
        ));
    }
    results.into_iter().all(|ok| ok)
}

fn invalidate(paths: &[PathBuf]) -> Result<(), CoverageError> {
    for path in paths {
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(CoverageError(format!(
                    "Cannot invalidate managed coverage artifact: {error}"
                )));
            }
        }
    }
    Ok(())
}

fn run_custom(root: &Path, command: &str) -> Result<CoverageBundle, CoverageError> {
    let report = root.join("coverage").join("lcov.info");
    invalidate(&[
        report.clone(),
        root.join("coverage").join("luacov.stats.out"),
        root.join("luacov.stats.out"),
    ])?;
    let code = run_shell(&Program::Shell(command), root);
    if code != 0 {
        return Err(CoverageError(format!(
            "Coverage command exited {code} in {}.",
            root.display()
        )));
    }
    let records = read_fresh_lcov(&report, root).map_err(|error| {
        CoverageError(format!(
            "Required LCOV report invalid or unavailable: {}: {error}",
            report.display()
        ))
    })?;
    Ok(CoverageBundle::fresh(&records, root))
}

pub fn run_coverage(
    root: &Path,
    files: &[PathBuf],
    command: Option<&str>,
    strict: bool,
) -> Result<Option<CoverageBundle>, CoverageError> {
    run_coverage_with_lua_shards(root, files, command, None, strict)
}

pub fn run_coverage_with_lua_shards(
    root: &Path,
    files: &[PathBuf],
    command: Option<&str>,
    lua_shards: Option<u32>,
    strict: bool,
) -> Result<Option<CoverageBundle>, CoverageError> {
    let root = resolve(root);
    let before = crate::stamp::snapshot(&root);
    let mut failed: Vec<&str> = files
        .iter()
        .filter_map(|file| language_of(file))
        .map(Language::name)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut managed: Option<crate::coverage::Records> = None;
    let result = if let Some(command) = command {
        run_custom(&root, command)
            .map(Some)
            .inspect(|_| failed.clear())
    } else {
        let languages: BTreeSet<Language> =
            files.iter().filter_map(|file| language_of(file)).collect();
        failed.clear();
        let concurrent: Vec<Language> = [
            Language::TypeScript,
            Language::Python,
            Language::Rust,
            Language::Go,
            Language::Java,
            Language::Clojure,
        ]
        .into_iter()
        .filter(|language| languages.contains(language))
        .collect();
        let run_one = |language: Language| -> bool {
            match language {
                Language::TypeScript => crate::runners::typescript::cover(&root, files),
                Language::Python => crate::runners::python::cover(&root, files),
                Language::Rust => cover_rust(&root, files),
                Language::Go => crate::runner_go::cover(&root, files),
                Language::Java => crate::runner_java::cover(&root, files),
                Language::Clojure => crate::runner_clojure::cover(&root),
                Language::Lua => true,
            }
        };
        if concurrent.len() <= 1 {
            for language in concurrent {
                if !run_one(language) {
                    failed.push(language.name());
                }
            }
        } else {
            let outcomes: Vec<(Language, bool)> = std::thread::scope(|scope| {
                let handles: Vec<_> = concurrent
                    .into_iter()
                    .map(|language| (language, scope.spawn(move || run_one(language))))
                    .collect();
                handles
                    .into_iter()
                    .map(|(language, handle)| (language, handle.join().unwrap_or(false)))
                    .collect()
            });
            for (language, ok) in outcomes {
                if !ok {
                    failed.push(language.name());
                }
            }
        }
        // Lua runs last and raises instead of returning false; the stamp below
        // still records every language, exactly as the original's `finally`.
        if languages.contains(&Language::Lua) {
            match crate::runners::lua::cover(&root, files, lua_shards) {
                Ok(records) => {
                    managed = records;
                    Ok(None)
                }
                Err(error) => {
                    failed.push(Language::Lua.name());
                    Err(error)
                }
            }
        } else {
            Ok(None)
        }
    };
    crate::stamp::record(&root, files, command, &failed, &before);
    let bundle = result?;
    if strict && !failed.is_empty() {
        failed.sort();
        return Err(CoverageError(format!(
            "No usable coverage for {}.",
            failed.join(", ")
        )));
    }
    if let Some(records) = managed {
        let mut bundle = crate::coverage::load_bundle(&root).map_err(CoverageError)?;
        bundle.add_fresh(&records, &root);
        return Ok(Some(bundle));
    }
    Ok(bundle)
}

pub fn stale_files(root: &Path, files: &[PathBuf], command: Option<&str>) -> Vec<PathBuf> {
    crate::stamp::stale_files(root, files, command)
}

pub const JACOCO_MAVEN: &[&str] = crate::runner_java::MAVEN;
