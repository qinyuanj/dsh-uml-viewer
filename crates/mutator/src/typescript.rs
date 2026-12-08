use crate::operators;
#[cfg(windows)]
use quality_core::process::cmd_quote;
use quality_core::{
    grammar::{Grammar, Node},
    language::{Language, is_test_file, language_of},
    paths::{relative_posix, resolve},
    runner::{modules_with, nearest},
    serde_json::{self, Value},
};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub fn grammar(path: &Path) -> Grammar {
    if path.to_string_lossy().ends_with(".tsx") {
        Grammar::Tsx
    } else {
        Grammar::TypeScript
    }
}

pub(crate) fn mentions_private(header: &str) -> bool {
    let word = |ch: char| ch.is_alphanumeric() || ch == '_';
    header.match_indices("private").any(|(at, _)| {
        let before = header[..at].chars().next_back();
        let after = header[at + "private".len()..].chars().next();
        !before.is_some_and(word) && !after.is_some_and(word)
    })
}

pub fn private(name: &str, header: &str) -> bool {
    name.starts_with('#') || mentions_private(header)
}

pub fn site(node: Node, token: &str) -> Option<(String, &'static str)> {
    operators::leaf(node, token, |token| {
        if token == ">>>" {
            return Some("<<");
        }
        operators::bitwise(token).or_else(|| operators::binary(token))
    })
}

pub fn test_plan(root: &Path, source: &Path) -> (Vec<String>, PathBuf) {
    let root = resolve(root);
    let directory = nearest(source, "package.json", &root).unwrap_or(root);
    (vec!["npm".into(), "test".into()], directory)
}

const VITEST_CONFIGS: &[&str] = &[
    "vitest.config.ts",
    "vitest.config.mts",
    "vitest.config.cts",
    "vitest.config.js",
    "vitest.config.mjs",
    "vitest.config.cjs",
];

fn json(path: &Path) -> Option<Value> {
    let value: Value = serde_json::from_str(&fs::read_to_string(path).ok()?).ok()?;
    value.is_object().then_some(value)
}

pub struct Coverage {
    pub script: String,
    pub report: PathBuf,
    pub custom: bool,
}

pub fn coverage(root: &Path, package: &Path, files: &[PathBuf]) -> Option<Coverage> {
    let data = json(&package.join("package.json"))?;
    let scripts = data.get("scripts").and_then(Value::as_object);
    let report = quality_core::runner::coverage_report(root, package, "typescript");
    let directory = report.parent().expect("coverage report directory");
    let custom = scripts.is_some_and(|scripts| scripts.contains_key("coverage"));
    let reports = crate::engine::command_path(package, directory);
    let report_text = crate::engine::command_path(package, &report);
    let mut install_spec: Option<String> = None;
    let command = if custom {
        vec!["npm".into(), "run".into(), "coverage".into()]
    } else {
        let uses_vitest = scripts
            .and_then(|scripts| scripts.get("test"))
            .is_some_and(|test| {
                test.as_str().map_or_else(
                    || test.to_string().contains("vitest"),
                    |s| s.contains("vitest"),
                )
            })
            || VITEST_CONFIGS
                .iter()
                .any(|name| package.join(name).is_file());
        if uses_vitest {
            if !package.join("node_modules/@vitest/coverage-v8").is_dir() {
                let installed = json(&package.join("node_modules/vitest/package.json"));
                let version = installed
                    .as_ref()
                    .and_then(|data| data.get("version"))
                    .and_then(Value::as_str);
                let spec = version.map_or_else(
                    || "@vitest/coverage-v8".into(),
                    |version| format!("@vitest/coverage-v8@{version}"),
                );
                install_spec = Some(spec);
            }
            #[cfg(windows)]
            let binary = package.join("node_modules/.bin/vitest.cmd");
            #[cfg(unix)]
            let binary = package.join("node_modules/.bin/vitest");
            let mut command = if binary.is_file() {
                vec![binary.to_string_lossy().into_owned()]
            } else {
                vec!["npx".into(), "vitest".into()]
            };
            command.extend([
                "run".into(),
                "--coverage".into(),
                "--coverage.reporter=lcov".into(),
                format!("--coverage.reportsDirectory={reports}"),
                "--coverage.reportOnFailure=true".into(),
            ]);
            let package = resolve(package);
            for file in files {
                if language_of(file) != Some(Language::TypeScript) || is_test_file(file) {
                    continue;
                }
                if let Some(relative) = relative_posix(&resolve(file), &package) {
                    command.push(format!("--coverage.include={relative}"));
                }
            }
            command
        } else {
            if !scripts.is_some_and(|scripts| scripts.contains_key("test")) {
                return None;
            }
            quality_core::runners::typescript::c8_command(&reports)
        }
    };
    let package_label = crate::engine::diagnostic_label(root, package);
    #[cfg(windows)]
    let script = {
        let mut script = format!("rmdir /s /q \"{reports}\" 2>nul & mkdir \"{reports}\" 2>nul");
        if let Some(spec) = install_spec {
            script.push_str(&format!(
                " & echo Installing {spec} so Vitest can write LCOV. The install happens in the copy; package.json and the lockfile are never changed in the project. 1>&2 & npm install --no-save --no-package-lock {spec} || (exit /b 0)"
            ));
        }
        let rendered = command
            .iter()
            .map(|arg| cmd_quote(arg))
            .collect::<Vec<_>>()
            .join(" ");
        let report_echo = cmd_quote(&report_text);
        script.push_str(&format!(
            " & {rendered} || (echo TypeScript coverage failed in {package_label}. TypeScript coverage will be N/A. 1>&2 & exit /b 0)"
        ));
        if !custom {
            script.push_str(&format!(
                " & ( if not exist \"{report_text}\" (echo TypeScript coverage wrote no {report_echo}. TypeScript coverage will be N/A. 1>&2) )"
            ));
        }
        script.push_str(" & exit /b 0");
        script
    };
    #[cfg(unix)]
    let script = {
        let q = quality_core::process::shlex_quote;
        let reports_q = q(&reports);
        let report_q = q(&report_text);
        let mut script = format!("rm -rf {reports_q} && mkdir -p {reports_q}");
        if let Some(spec) = install_spec {
            let spec_q = q(&spec);
            script.push_str(&format!(
                "; echo \"Installing {spec} so Vitest can write LCOV. The install happens in the copy; package.json and the lockfile are never changed in the project.\" >&2; npm install --no-save --no-package-lock {spec_q} || true"
            ));
        }
        let rendered = command
            .iter()
            .map(|arg| q(arg))
            .collect::<Vec<_>>()
            .join(" ");
        script.push_str(&format!(
            "; {rendered} || echo \"TypeScript coverage failed in {package_label}. TypeScript coverage will be N/A.\" >&2"
        ));
        if !custom {
            script.push_str(&format!(
                "; if [ ! -f {report_q} ]; then echo \"TypeScript coverage wrote no {report_text}. TypeScript coverage will be N/A.\" >&2; fi"
            ));
        }
        script.push_str("; exit 0");
        script
    };
    Some(Coverage {
        script,
        report: if custom {
            PathBuf::from("coverage/lcov.info")
        } else {
            report
                .strip_prefix(resolve(root))
                .unwrap_or(&report)
                .to_path_buf()
        },
        custom,
    })
}

pub fn coverage_roots(root: &Path, files: &[PathBuf]) -> Vec<PathBuf> {
    modules_with(files, Language::TypeScript, "package.json", root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    #[test]
    fn typescript_plan_is_npm_test_at_the_nearest_package() {
        let root = crate::scratch::fixture().join(format!(
            "mutator-typescript-plan-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/a.ts"), "export const a = 1;\n").unwrap();
        assert_eq!(
            test_plan(&root, &root.join("src/a.ts")),
            (vec!["npm".into(), "test".into()], resolve(&root))
        );
        fs::write(root.join("package.json"), "{}\n").unwrap();
        fs::create_dir_all(root.join("nested/src")).unwrap();
        fs::write(root.join("nested/src/a.ts"), "export const a = 1;\n").unwrap();
        fs::write(root.join("nested/package.json"), "{}\n").unwrap();
        assert_eq!(
            test_plan(&root, &root.join("nested/src/a.ts")).1,
            root.join("nested")
        );
        let _ = fs::remove_dir_all(&root);
    }
}
