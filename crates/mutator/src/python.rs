use crate::operators;
use quality_core::{
    grammar::Node,
    paths::{posix, resolve},
    runner::nearest,
};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

pub fn private(name: &str) -> bool {
    if name.starts_with("__") && name.ends_with("__") {
        return false;
    }
    name.starts_with('_')
}

fn in_annotation(node: Node) -> bool {
    let mut current = node.parent();
    while let Some(ancestor) = current {
        if ancestor.kind() == "type" {
            return true;
        }
        current = ancestor.parent();
    }
    false
}

pub fn site(node: Node, token: &str) -> Option<(String, &'static str)> {
    operators::leaf(node, token, |token| {
        if let Some(mutant) = operators::bitwise(token) {
            return (!in_annotation(node)).then_some(mutant);
        }
        operators::binary(token)
    })
}

pub fn interpreter(directory: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        for name in [".venv", "venv"] {
            let candidate = directory.join(name).join("Scripts/python.exe");
            if candidate.is_file() {
                return candidate;
            }
        }
        PathBuf::from("python")
    }
    #[cfg(unix)]
    {
        for name in [".venv", "venv"] {
            for bin in ["bin/python", "bin/python3"] {
                let candidate = directory.join(name).join(bin);
                if candidate.is_file() {
                    return candidate;
                }
            }
        }
        if quality_core::process::which("python3").is_some() {
            PathBuf::from("python3")
        } else {
            PathBuf::from("python")
        }
    }
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

pub fn uses_pytest(directory: &Path) -> bool {
    directory.join("pytest.ini").is_file()
        || directory.join("conftest.py").is_file()
        || directory.join("tests/conftest.py").is_file()
        || directory.join("test/conftest.py").is_file()
        || read(&directory.join("pyproject.toml")).contains("pytest")
        || (directory.join("setup.cfg").is_file()
            && read(&directory.join("setup.cfg")).contains("pytest"))
}

pub fn test_plan(root: &Path, source: &Path) -> (Vec<String>, PathBuf) {
    let root = resolve(root);
    let directory = ["pyproject.toml", "pytest.ini", "setup.cfg"]
        .iter()
        .find_map(|marker| nearest(source, marker, &root))
        .unwrap_or_else(|| root.clone());
    let interpreter = interpreter(&directory);
    let mut command = vec![interpreter.to_string_lossy().into_owned(), "-m".into()];
    if uses_pytest(&directory) {
        command.push("pytest".into());
    } else {
        command.extend(["unittest".into(), "discover".into()]);
    }
    (command, directory)
}

pub fn coverage_roots(root: &Path, files: &[PathBuf]) -> Vec<PathBuf> {
    const MARKERS: &[&str] = &[
        "pyproject.toml",
        "setup.cfg",
        "setup.py",
        "pytest.ini",
        "tox.ini",
    ];
    let root = resolve(root);
    let found: BTreeSet<String> = files
        .iter()
        .filter(|file| file.extension().is_some_and(|ext| ext == "py"))
        .map(|file| {
            let package = MARKERS
                .iter()
                .find_map(|marker| nearest(file, marker, &root))
                .unwrap_or_else(|| root.clone());
            posix(&resolve(&package))
        })
        .collect();
    found.into_iter().map(PathBuf::from).collect()
}

pub fn coverage_sources(package: &Path, files: &[PathBuf]) -> String {
    let package = resolve(package);
    let tops: BTreeSet<String> = files
        .iter()
        .filter(|file| file.extension().is_some_and(|ext| ext == "py"))
        .filter(|file| !quality_core::language::is_test_file(file))
        .filter_map(|file| {
            resolve(file)
                .strip_prefix(&package)
                .ok()?
                .components()
                .next()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
        })
        .collect();
    tops.into_iter().collect::<Vec<_>>().join(",")
}

pub struct Coverage {
    pub script: String,
    pub report: PathBuf,
}

pub fn coverage(root: &Path, package: &Path, files: &[PathBuf]) -> Coverage {
    let report = quality_core::runner::coverage_report(root, package, "python");
    let directory = report.parent().expect("coverage report directory");
    let data = directory.join(".coverage");
    let directory_text = crate::engine::command_path(package, directory);
    let report_text = crate::engine::command_path(package, &report);
    let data_text = crate::engine::command_path(package, &data);
    let package_label = crate::engine::diagnostic_label(root, package);
    #[cfg(windows)]
    let script = {
        let py = quality_core::process::cmd_quote(&interpreter(package).display().to_string());
        let source = coverage_sources(package, files);
        let source = if source.is_empty() {
            String::new()
        } else {
            format!(" --source={}", quality_core::process::cmd_quote(&source))
        };
        let run = format!("{py} -m coverage run --data-file=\"{data_text}\"{source}");
        let tests = if uses_pytest(package) {
            format!(
                "{py} -c \"import pytest\" 2>nul & ( if not errorlevel 1 ({run} -m pytest) else (echo pytest is missing in {package_label}. Falling back to unittest. 1>&2 & {run} -m unittest discover -s .) )"
            )
        } else {
            format!("{run} -m unittest discover -s .")
        };
        let report_echo = quality_core::process::cmd_quote(&report_text);
        format!(
            "mkdir \"{directory_text}\" 2>nul & del /f /q \"{report_text}\" \"{data_text}\" 2>nul & \
             {py} -c \"import coverage\" 2>nul || (echo coverage is missing in {package_label}; {py} cannot import it. Python coverage will be N/A. 1>&2 & exit /b 0) & \
             {tests} & \
             {py} -m coverage lcov --data-file=\"{data_text}\" -o \"{report_text}\" & \
             ( if not exist \"{report_text}\" (echo Python coverage wrote no {report_echo}. Python coverage will be N/A. 1>&2) ) & exit /b 0"
        )
    };
    #[cfg(unix)]
    let script = {
        let q = quality_core::process::shlex_quote;
        let py = q(&interpreter(package).display().to_string());
        let dir_q = q(&directory_text);
        let report_q = q(&report_text);
        let data_q = q(&data_text);
        let label_q = q(&package_label);
        let source = coverage_sources(package, files);
        let source = if source.is_empty() {
            String::new()
        } else {
            format!(" --source={}", q(&source))
        };
        let run = format!("{py} -m coverage run --data-file={data_q}{source}");
        let tests = if uses_pytest(package) {
            format!(
                "if {py} -c 'import pytest' 2>/dev/null; then {run} -m pytest; else echo \"pytest is missing in {package_label}. Falling back to unittest.\" >&2; {run} -m unittest discover -s .; fi"
            )
        } else {
            format!("{run} -m unittest discover -s .")
        };
        format!(
            "mkdir -p {dir_q} && rm -f {report_q} {data_q}; \
             if ! {py} -c 'import coverage' 2>/dev/null; then echo \"coverage is missing in \" {label_q} \"; \" {py} \" cannot import it. Python coverage will be N/A.\" >&2; exit 0; fi; \
             {tests}; \
             {py} -m coverage lcov --data-file={data_q} -o {report_q}; \
             if [ ! -f {report_q} ]; then echo \"Python coverage wrote no {report_text}. Python coverage will be N/A.\" >&2; fi; exit 0"
        )
    };
    Coverage {
        script,
        report: report
            .strip_prefix(resolve(root))
            .unwrap_or(&report)
            .to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    struct Project(PathBuf);
    impl Project {
        fn new(name: &str) -> Self {
            let directory = crate::scratch::fixture().join(format!(
                "mutator-python-plan-{}-{}-{name}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&directory).unwrap();
            Self(quality_core::paths::resolve(&directory))
        }
        fn write(&self, relative: &str, text: &str) {
            let path = self.0.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
    }
    impl Drop for Project {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn python_commands_detect_pytest_and_markers() {
        let root = Project::new("proj");
        assert!(!uses_pytest(&root.0));
        root.write("sub/app.py", "x = 1\n");
        let (command, directory) = test_plan(&root.0, &root.0.join("sub/app.py"));
        assert_eq!(directory, root.0);
        assert_eq!(command[1..], ["-m", "unittest", "discover"]);

        root.write("sub/setup.cfg", "[tool:pytest]\n");
        assert!(uses_pytest(&root.0.join("sub")));
        assert_eq!(
            test_plan(&root.0, &root.0.join("sub/app.py")).1,
            root.0.join("sub")
        );
        root.write("pytest.ini", "[pytest]\n");
        assert_eq!(test_plan(&root.0, &root.0.join("sub/app.py")).1, root.0);
        root.write("sub/pytest.ini", "[pytest]\n");
        root.write("pyproject.toml", "[project]\n");
        assert_eq!(test_plan(&root.0, &root.0.join("sub/app.py")).1, root.0);
    }
}
