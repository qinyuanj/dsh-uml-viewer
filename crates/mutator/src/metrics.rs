use crate::cli::LineFilter;
use crate::sites::{Form, Site, mutation_file, mutation_namespace};
use quality_core::edn::Value;
use quality_core::language::SKIP_DIRS;
use quality_core::paths::{relative_posix, resolve};
use quality_core::process::{self, Program};
use quality_core::sha2::{Digest, Sha256};
use quality_core::snapshot::{decimal, string};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default)]
pub struct PriorForm {
    pub digest: String,
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ChangedInput {
    pub path: String,
    pub deleted: bool,
}
impl ChangedInput {
    pub fn changed(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            deleted: false,
        }
    }
    pub fn deleted(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            deleted: true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangedInputs {
    pub inputs: BTreeSet<ChangedInput>,
    pub confirmed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum TestInputScope {
    #[default]
    Global,
    Changed(ChangedInputs),
}
impl TestInputScope {
    pub fn global() -> Self {
        Self::Global
    }
    pub fn changed(inputs: impl IntoIterator<Item = ChangedInput>) -> Self {
        Self::Changed(ChangedInputs {
            inputs: inputs.into_iter().collect(),
            confirmed: true,
        })
    }
    pub fn tag(&self) -> &'static str {
        match self {
            Self::Global => "global-v1",
            Self::Changed(_) => "changed-v1",
        }
    }
    pub fn canonical(&self) -> String {
        match self {
            Self::Global => self.tag().to_string(),
            Self::Changed(scope) => {
                let mut text = self.tag().to_string();
                if !scope.confirmed {
                    text.push_str("\nunconfirmed");
                }
                for input in &scope.inputs {
                    text.push('\n');
                    text.push(if input.deleted { 'D' } else { 'F' });
                    text.push_str(&format!(" {}:{}", input.path.len(), input.path));
                }
                text
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct History {
    pub forms: BTreeMap<(String, String), PriorForm>,
    pub outcomes: BTreeMap<String, String>,
    pub test_input: Option<String>,
    pub test_input_scope: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub action: String,
    pub reason: String,
    pub previous: String,
}
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub path: PathBuf,
    pub data: Value,
}

pub fn source_key(path: &Path, root: &Path) -> io::Result<String> {
    relative_posix(&resolve(path), &resolve(root)).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "source is outside project root",
        )
    })
}
fn namespace_parts(namespace: &str) -> io::Result<Vec<String>> {
    let normalized = namespace.replace('\\', "/").replace("::", "/");
    let mut parts = Vec::new();
    for part in normalized.split('/') {
        if matches!(part, "" | "." | "..")
            || Path::new(part).components().count() != 1
            || part.contains(':')
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("unsafe namespace {namespace:?}"),
            ));
        }
        parts.push(part.to_string());
    }
    Ok(parts)
}
pub fn snapshot_path(root: &Path, namespace: &str) -> io::Result<PathBuf> {
    let parts = namespace_parts(namespace)?;
    let mut path = root.join(".metrics").join("mutate");
    for part in &parts {
        path.push(part);
    }
    path.set_file_name(format!("{}.edn", parts.last().unwrap()));
    Ok(path)
}
fn real_directory(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
        Ok(metadata) if metadata.file_type().is_symlink() => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("snapshot path is a symlink: {}", path.display()),
        )),
        Ok(metadata) if !metadata.is_dir() => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("snapshot path is not a directory: {}", path.display()),
        )),
        Ok(_) => Ok(true),
    }
}
fn open_directory(path: &Path) -> io::Result<()> {
    match fs::create_dir(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            real_directory(path)?;
            Ok(())
        }
        Err(error) => Err(error),
    }
}
fn check_snapshot_file(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("snapshot path is not a file: {}", path.display()),
            ))
        }
        Ok(_) => Ok(()),
    }
}

fn value_string(value: &Value) -> Option<&str> {
    match value {
        Value::String(text) => Some(text),
        _ => None,
    }
}
fn get<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    let Value::Map(fields) = value else {
        return None;
    };
    fields
        .iter()
        .find(|(name, _)| value_string(name) == Some(key))
        .map(|(_, value)| value)
}
fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    get(value, key).and_then(value_string)
}
fn assoc(value: &mut Value, key: &str, item: Value) {
    value.assoc(Value::String(key.to_string()), item);
}
fn forms_of(data: &Value) -> Vec<Value> {
    match get(data, "forms") {
        Some(Value::Vector(forms)) => forms
            .iter()
            .filter(|form| matches!(form, Value::Map(_)))
            .cloned()
            .collect(),
        _ => Vec::new(),
    }
}
fn outcomes_of(data: &Value) -> BTreeMap<String, String> {
    let Some(Value::Map(pairs)) = get(data, "outcomes") else {
        return BTreeMap::new();
    };
    pairs
        .iter()
        .filter_map(|(key, value)| {
            let key = value_string(key)?;
            let status = value_string(value)?;
            let status = status.strip_prefix(':').unwrap_or(status);
            matches!(status, "killed" | "survived").then(|| (key.to_string(), status.to_string()))
        })
        .collect()
}
fn form_file<'a>(form: &'a Value, data: &'a Value) -> Option<&'a str> {
    text(form, "file")
        .filter(|file| !file.is_empty())
        .or_else(|| text(data, "source"))
}
fn edn_files(directory: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            edn_files(&path, files);
        } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "edn") {
            files.push(path);
        }
    }
}
pub fn read_snapshots(root: &Path) -> Vec<Snapshot> {
    let base = root.join(".metrics");
    if !matches!(real_directory(&base), Ok(true)) {
        return Vec::new();
    }
    let base = base.join("mutate");
    if !matches!(real_directory(&base), Ok(true)) {
        return Vec::new();
    }
    let mut paths = Vec::new();
    edn_files(&base, &mut paths);
    paths.sort();
    paths
        .into_iter()
        .filter_map(|path| {
            let data = parse(&fs::read_to_string(&path).ok()?)?;
            matches!(data, Value::Map(_)).then_some(Snapshot { path, data })
        })
        .collect()
}
pub fn load_history(root: &Path, file_key: &str) -> History {
    let mut history = History::default();
    for snapshot in read_snapshots(root) {
        let data = &snapshot.data;
        if !mentions_file(data, file_key) {
            continue;
        }
        let Some(namespace) = text(data, "namespace") else {
            continue;
        };
        history.test_input = text(data, "test-input").map(str::to_string);
        history.test_input_scope = text(data, "test-input-scope").map(str::to_string);
        for form in forms_of(data) {
            if form_file(&form, data) != Some(file_key) {
                continue;
            }
            let (Some(id), Some(digest)) = (text(&form, "id"), text(&form, "hash")) else {
                continue;
            };
            history.forms.insert(
                (namespace.to_string(), id.to_string()),
                PriorForm {
                    digest: digest.to_string(),
                },
            );
        }
        history.outcomes.extend(
            outcomes_of(data)
                .into_iter()
                .filter(|(id, _)| mutation_file(id).as_deref() == Some(file_key)),
        );
    }
    history
}

pub fn digests(forms: &[Form]) -> BTreeMap<(String, String), String> {
    forms
        .iter()
        .map(|form| {
            (
                (form.namespace.clone(), form.id.clone()),
                form.digest.clone(),
            )
        })
        .collect()
}

#[derive(Clone, Copy)]
enum InputWalk {
    Global,
    Changed,
}

enum InputSource {
    File(PathBuf),
    Bytes(Vec<u8>),
}

#[derive(Default)]
struct InputFiles(BTreeMap<String, InputSource>);
impl InputFiles {
    fn insert_file(&mut self, key: String, path: PathBuf) {
        self.0.insert(key, InputSource::File(path));
    }

    fn insert_bytes(&mut self, key: String, bytes: Vec<u8>) {
        self.0.insert(key, InputSource::Bytes(bytes));
    }
}

fn is_ignored_input_dir(name: &str) -> bool {
    SKIP_DIRS.contains(&name) || matches!(name, ".agents" | ".claude" | ".scratch")
}

fn walk_inputs(
    root: &Path,
    directory: &Path,
    prefix: &str,
    mode: InputWalk,
    found: &mut InputFiles,
) -> io::Result<()> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(directory)? {
        entries.push(entry?);
    }
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let key = match mode {
            InputWalk::Global => match relative_posix(&path, root) {
                Some(key) => key,
                None => continue,
            },
            InputWalk::Changed => format!("{prefix}/{name}"),
        };
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            if !is_ignored_input_dir(&name) {
                walk_inputs(root, &path, &key, mode, found)?;
            }
            continue;
        }
        if !kind.is_file() {
            continue;
        }
        if matches!(mode, InputWalk::Global)
            && (name == ".coverage" || name.starts_with(".coverage."))
        {
            continue;
        }
        let stored = match mode {
            InputWalk::Global => key,
            InputWalk::Changed => format!("F:{key}"),
        };
        found.insert_file(stored, path);
    }
    Ok(())
}

fn global_inputs(root: &Path) -> io::Result<InputFiles> {
    let mut files = InputFiles::default();
    walk_inputs(root, root, "", InputWalk::Global, &mut files)?;
    Ok(files)
}

fn declared_path(root: &Path, input: &ChangedInput) -> PathBuf {
    let path = Path::new(&input.path);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    }
}

fn project_key(root: &Path, path: &Path) -> io::Result<String> {
    let key = relative_posix(path, root).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "deleted input is outside project root",
        )
    })?;
    if key == ".." || key.starts_with("../") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "deleted input is outside project root",
        ));
    }
    Ok(key)
}

fn git_blob(root: &Path, key: &str) -> io::Result<Vec<u8>> {
    let argv = [
        "git".to_string(),
        "-C".to_string(),
        root.to_string_lossy().into_owned(),
        "show".to_string(),
        format!("HEAD:{key}"),
    ];
    let output = process::output(&Program::Argv(&argv), root)?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(io::Error::other(format!(
            "git cannot read deleted input {key}: {detail}"
        )));
    }
    Ok(output.stdout)
}

fn changed_inputs(root: &Path, changed: &ChangedInputs) -> io::Result<InputFiles> {
    if !changed.confirmed {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "changed inputs are not confirmed",
        ));
    }
    if changed.inputs.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "no changed inputs were declared",
        ));
    }
    let mut files = InputFiles::default();
    for input in &changed.inputs {
        let path = declared_path(root, input);
        if input.deleted {
            if !resolve(&path).starts_with(root) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "deleted input is outside project root",
                ));
            }
            let key = project_key(root, &path)?;
            files.insert_bytes(format!("D:{key}"), git_blob(root, &key)?);
            continue;
        }
        let metadata = fs::symlink_metadata(&path)?;
        if metadata.file_type().is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("changed input is a symlink: {}", input.path),
            ));
        }
        let key = relative_posix(&path, root)
            .unwrap_or_else(|| path.to_string_lossy().replace('\\', "/"));
        if metadata.is_dir() {
            walk_inputs(root, &path, &key, InputWalk::Changed, &mut files)?;
        } else if metadata.is_file() {
            files.insert_file(format!("F:{key}"), path);
        } else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "changed input is not a regular file or directory: {}",
                    input.path
                ),
            ));
        }
    }
    Ok(files)
}

fn normalized_command(raw_root: &Path, resolved_root: &Path, command: &str) -> String {
    let raw = raw_root.to_string_lossy().into_owned();
    let resolved = resolved_root.to_string_lossy().into_owned();
    [raw, resolved]
        .into_iter()
        .flat_map(|spelling| [spelling.clone(), spelling.replace('\\', "/")])
        .fold(command.to_string(), |text, spelling| {
            text.replace(&spelling, "<root>")
        })
}

fn hash_inputs(scope: &TestInputScope, command: &str, files: InputFiles) -> io::Result<String> {
    use std::io::Read;

    let canonical = scope.canonical();
    let mut hash = Sha256::new();
    hash.update(format!("mutator-test-input-{}\n", scope.tag()).as_bytes());
    hash.update(format!("scope {}\0{}\0", canonical.len(), canonical).as_bytes());
    hash.update(format!("command {}\0{}\0", command.len(), command).as_bytes());
    let mut buffer = Vec::new();
    for (path, source) in files.0 {
        let bytes: &[u8] = match &source {
            InputSource::Bytes(bytes) => bytes,
            InputSource::File(disk_path) => {
                buffer.clear();
                fs::File::open(disk_path)?.read_to_end(&mut buffer)?;
                &buffer
            }
        };
        hash.update(format!("file {}\0{}\0{}\0", path.len(), path, bytes.len()).as_bytes());
        hash.update(bytes);
    }
    Ok(format!("{:x}", hash.finalize()))
}

pub fn test_input_digest(root: &Path, command: &str) -> io::Result<String> {
    test_input_digest_with(root, command, &TestInputScope::Global)
}

pub fn test_input_digest_with(
    root: &Path,
    command: &str,
    scope: &TestInputScope,
) -> io::Result<String> {
    let raw_root = root.to_path_buf();
    let root = resolve(root);
    let command = normalized_command(&raw_root, &root, command);
    let files = match scope {
        TestInputScope::Global => global_inputs(&root)?,
        TestInputScope::Changed(changed) => changed_inputs(&root, changed)?,
    };
    hash_inputs(scope, &command, files)
}

pub fn unchanged(forms: &[Form], history: &History) -> bool {
    let current = digests(forms);
    current.len() == history.forms.len()
        && current.iter().all(|(key, digest)| {
            history
                .forms
                .get(key)
                .is_some_and(|prior| prior.digest == *digest)
        })
}

#[derive(Clone, Copy)]
pub struct DecideContext<'a> {
    pub mutate_all: bool,
    pub lines: Option<&'a LineFilter>,
    pub test_input: Option<&'a str>,
    pub scope: Option<&'a TestInputScope>,
}

fn survived_reuse(
    history: &History,
    scope: Option<&TestInputScope>,
    test_input: Option<&str>,
) -> bool {
    let (Some(scope), Some(test_input)) = (scope, test_input) else {
        return false;
    };
    let canonical = scope.canonical();
    history.test_input_scope.as_deref() == Some(canonical.as_str())
        && history.test_input.as_deref() == Some(test_input)
}

pub fn decide(
    sites: &[Site],
    covered: &BTreeMap<String, bool>,
    history: &History,
    forms: &[Form],
    context: DecideContext<'_>,
) -> BTreeMap<String, Decision> {
    let reusable = survived_reuse(history, context.scope, context.test_input);
    let digests: BTreeMap<_, _> = forms
        .iter()
        .map(|form| ((form.namespace.clone(), form.id.clone()), &form.digest))
        .collect();
    sites
        .iter()
        .map(|site| {
            let previous = history
                .outcomes
                .get(&site.mutation_id)
                .map_or("none", String::as_str);
            let key = (site.namespace.clone(), site.form_id.clone());
            let prior = history.forms.get(&key);
            let (action, reason) = if !covered.get(&site.mutation_id).copied().unwrap_or(false) {
                ("uncovered", "uncovered")
            } else if context
                .lines
                .is_some_and(|lines| !lines.contains(&site.file, site.line))
            {
                ("excluded", "line-filter")
            } else if context.mutate_all {
                ("executed", "explicit-all")
            } else if prior.is_none() {
                ("executed", "no-history")
            } else if digests.get(&key).copied() != prior.map(|prior| &prior.digest) {
                ("executed", "digest-changed")
            } else if previous == "killed" {
                ("reused", "unchanged-killed")
            } else if previous == "survived" && reusable {
                ("reused", "unchanged-survived")
            } else if previous == "survived" {
                ("executed", "test-input-changed")
            } else {
                ("executed", "id-changed")
            };
            (
                site.mutation_id.clone(),
                Decision {
                    action: action.to_string(),
                    reason: reason.to_string(),
                    previous: previous.to_string(),
                },
            )
        })
        .collect()
}
pub fn carry_forward(
    sites: &[Site],
    covered: &BTreeMap<String, bool>,
    history: &History,
    forms: &[Form],
    test_input: Option<&str>,
    scope: Option<&TestInputScope>,
) -> BTreeMap<String, String> {
    let digests: BTreeMap<_, _> = forms
        .iter()
        .map(|form| ((form.namespace.clone(), form.id.clone()), &form.digest))
        .collect();
    sites
        .iter()
        .filter_map(|site| {
            if !covered.get(&site.mutation_id).copied().unwrap_or(false) {
                return None;
            }
            let key = (site.namespace.clone(), site.form_id.clone());
            let prior = history.forms.get(&key)?;
            if digests.get(&key).copied() != Some(&prior.digest) {
                return None;
            }
            let outcome = history.outcomes.get(&site.mutation_id)?;
            if outcome == "survived" && !survived_reuse(history, scope, test_input) {
                return None;
            }
            Some((site.mutation_id.clone(), outcome.clone()))
        })
        .collect()
}
pub fn tally_forms(
    forms: &mut [Form],
    sites: &[Site],
    covered: &BTreeMap<String, bool>,
    outcomes: &BTreeMap<String, String>,
    lines: Option<&LineFilter>,
) {
    for form in forms {
        form.killed = 0;
        form.survived = 0;
        form.uncovered = 0;
        form.sites = 0;
        for site in sites
            .iter()
            .filter(|site| site.namespace == form.namespace && site.form_id == form.id)
        {
            form.sites += 1;
            if !covered.get(&site.mutation_id).copied().unwrap_or(false) {
                form.uncovered += 1;
                continue;
            }
            match outcomes.get(&site.mutation_id).map(String::as_str) {
                Some("killed") => form.killed += 1,
                Some("survived") => form.survived += 1,
                _ if lines.is_none() => form.survived += 1,
                _ => (),
            }
        }
    }
}

fn map(fields: Vec<(&str, Value)>) -> Value {
    Value::Map(
        fields
            .into_iter()
            .map(|(key, value)| (Value::String(key.to_string()), value))
            .collect(),
    )
}
fn s(value: &str) -> Value {
    Value::String(value.to_string())
}
fn n(value: usize) -> Value {
    Value::Integer(value as i64)
}
fn render_form(form: &Form) -> Value {
    map(vec![
        ("id", s(&form.id)),
        ("kind", s(if form.private { "defn-" } else { "defn" })),
        ("file", s(&form.file)),
        ("line", n(form.line)),
        ("end-line", n(form.end_line)),
        ("hash", s(&form.digest)),
        ("killed", n(form.killed)),
        ("survived", n(form.survived)),
        ("uncovered", n(form.uncovered)),
        ("sites", n(form.sites)),
    ])
}
fn keyword_key(key: &str) -> bool {
    let mut chars = key.chars();
    chars
        .next()
        .is_some_and(|ch| ch.is_ascii_alphabetic() || "*+!_?".contains(ch))
        && chars.all(|ch| ch.is_ascii_alphanumeric() || "*+!_?-./".contains(ch))
}
fn render(value: &Value) -> String {
    match value {
        Value::Nil => "nil".to_string(),
        Value::Bool(value) => value.to_string(),
        Value::Integer(value) => value.to_string(),
        Value::Float(value) => decimal(*value, 4),
        Value::String(value) | Value::Symbol(value) => string(value),
        Value::Keyword(value) => format!(":{value}"),
        Value::Vector(items) | Value::Set(items) => format!(
            "[{}]",
            items.iter().map(render).collect::<Vec<_>>().join(" ")
        ),
        Value::Map(fields) => format!(
            "{{{}}}",
            fields
                .iter()
                .map(|(key, value)| {
                    let key = match key {
                        Value::String(key) if keyword_key(key) => format!(":{key}"),
                        _ => render(key),
                    };
                    format!("{key} {}", render(value))
                })
                .collect::<Vec<_>>()
                .join(" ")
        ),
        Value::Tagged(_, value) => render(value),
    }
}
pub struct SnapshotContent<'a> {
    pub namespace: &'a str,
    pub source: &'a str,
    pub forms: Vec<Value>,
    pub outcomes: &'a BTreeMap<String, String>,
    pub test_input: Option<&'a str>,
    pub test_input_scope: Option<&'a str>,
    pub tested_at: &'a str,
    pub isolation: &'a str,
}
pub fn render_snapshot(content: SnapshotContent<'_>) -> String {
    let SnapshotContent {
        namespace,
        source,
        forms,
        outcomes,
        test_input,
        test_input_scope,
        tested_at,
        isolation,
    } = content;
    let outcomes = Value::Map(
        outcomes
            .iter()
            .map(|(id, status)| (s(id), Value::Keyword(status.clone())))
            .collect(),
    );
    let mut fields = vec![
        ("version", n(1)),
        ("tested-at", s(tested_at)),
        ("isolation", Value::Keyword(isolation.to_string())),
        ("source", s(source)),
        ("namespace", s(namespace)),
    ];
    if let (Some(test_input), Some(test_input_scope)) = (test_input, test_input_scope) {
        fields.push(("test-input", s(test_input)));
        fields.push(("test-input-scope", s(test_input_scope)));
    }
    fields.push(("outcomes", outcomes));
    fields.push(("forms", Value::Vector(forms)));
    let data = map(fields);
    format!("{}\n", render(&data))
}
fn mentions_file(data: &Value, file_key: &str) -> bool {
    text(data, "source") == Some(file_key)
        || outcomes_of(data)
            .keys()
            .any(|id| mutation_file(id).as_deref() == Some(file_key))
        || forms_of(data)
            .iter()
            .any(|form| form_file(form, data) == Some(file_key))
}
fn file_only(data: &Value, file_key: &str) -> bool {
    let forms = forms_of(data);
    if forms.is_empty() {
        text(data, "source") == Some(file_key)
    } else {
        forms
            .iter()
            .all(|form| form_file(form, data) == Some(file_key))
    }
}
fn form_order(form: &Value) -> (String, i64, String) {
    let file = text(form, "file").unwrap_or("None").to_string();
    let line = match get(form, "line") {
        Some(Value::Integer(line)) => *line,
        Some(Value::String(line)) => line.parse().unwrap_or(0),
        _ => 0,
    };
    (file, line, text(form, "id").unwrap_or("None").to_string())
}
fn remove_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}
fn remove_empty_dirs(directory: &Path) -> io::Result<()> {
    let Ok(metadata) = fs::symlink_metadata(directory) else {
        return Ok(());
    };
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            remove_empty_dirs(&path)?;
            if fs::read_dir(&path)?.next().is_none() {
                fs::remove_dir(path)?;
            }
        }
    }
    Ok(())
}
pub struct PublishRequest<'a> {
    pub file_key: &'a str,
    pub forms: &'a [Form],
    pub outcomes: &'a BTreeMap<String, String>,
    pub test_input: Option<&'a str>,
    pub test_input_scope: Option<&'a str>,
    pub tested_at: &'a str,
    pub isolation: &'a str,
}
pub fn write_results(root: &Path, request: PublishRequest<'_>) -> io::Result<Vec<PathBuf>> {
    let PublishRequest {
        file_key,
        forms,
        outcomes,
        test_input,
        test_input_scope,
        tested_at,
        isolation,
    } = request;
    let root = resolve(root);
    let metrics = root.join(".metrics");
    open_directory(&metrics)?;
    open_directory(&metrics.join("mutate"))?;
    let existing = read_snapshots(&root);
    let mut retained: BTreeMap<String, (Vec<Value>, BTreeMap<String, String>)> = BTreeMap::new();
    let mut touched = BTreeSet::new();
    for snapshot in &existing {
        let data = &snapshot.data;
        let Some(namespace) = text(data, "namespace") else {
            continue;
        };
        if mentions_file(data, file_key) {
            touched.insert(namespace.to_string());
        }
        let (kept_forms, kept_outcomes) = retained.entry(namespace.to_string()).or_default();
        for mut form in forms_of(data) {
            let file = form_file(&form, data).map(str::to_string);
            if file.as_deref() == Some(file_key) {
                continue;
            }
            assoc(&mut form, "file", file.map_or(Value::Nil, |file| s(&file)));
            kept_forms.push(form);
        }
        kept_outcomes.extend(
            outcomes_of(data)
                .into_iter()
                .filter(|(id, _)| mutation_file(id).as_deref() != Some(file_key)),
        );
    }
    let mut incoming: BTreeMap<String, Vec<&Form>> = BTreeMap::new();
    for form in forms {
        incoming
            .entry(form.namespace.clone())
            .or_default()
            .push(form);
        touched.insert(form.namespace.clone());
    }
    let mut written = Vec::new();
    let mut canonical = BTreeSet::new();
    for namespace in &touched {
        let path = snapshot_path(&root, namespace)?;
        let parts = namespace_parts(namespace)?;
        let mut directory = metrics.join("mutate");
        for part in &parts[..parts.len() - 1] {
            directory.push(part);
            open_directory(&directory)?;
        }
        check_snapshot_file(&path)?;
        canonical.insert(resolve(&path));
        let (mut kept, mut merged) = retained.remove(namespace).unwrap_or_default();
        let fresh = incoming.get(namespace).cloned().unwrap_or_default();
        let source = fresh
            .first()
            .map(|form| form.file.clone())
            .or_else(|| {
                kept.first()
                    .and_then(|form| text(form, "file"))
                    .filter(|file| !file.is_empty())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| file_key.to_string());
        kept.extend(fresh.iter().map(|form| render_form(form)));
        let mut unique = Vec::new();
        let mut seen = Vec::new();
        for form in kept {
            let key = ["file", "id", "line", "hash"]
                .map(|key| get(&form, key).cloned().unwrap_or(Value::Nil));
            if !seen.contains(&key) {
                seen.push(key);
                unique.push(form);
            }
        }
        unique.sort_by_key(form_order);
        if !fresh.is_empty() {
            merged.extend(
                outcomes
                    .iter()
                    .filter(|(id, status)| {
                        mutation_file(id).as_deref() == Some(file_key)
                            && mutation_namespace(id).as_deref() == Some(namespace)
                            && matches!(status.as_str(), "killed" | "survived")
                    })
                    .map(|(id, status)| (id.clone(), status.clone())),
            );
        }
        if unique.is_empty() && merged.is_empty() {
            remove_if_exists(&path)?;
        } else {
            quality_core::atomic::write_bytes(
                &path,
                render_snapshot(SnapshotContent {
                    namespace,
                    source: &source,
                    forms: unique,
                    outcomes: &merged,
                    test_input,
                    test_input_scope,
                    tested_at,
                    isolation,
                })
                .as_bytes(),
            )?;
            written.push(path);
        }
    }
    for snapshot in existing {
        if canonical.contains(&resolve(&snapshot.path)) {
            continue;
        }
        if text(&snapshot.data, "namespace").is_some_and(|namespace| touched.contains(namespace))
            || file_only(&snapshot.data, file_key)
        {
            remove_if_exists(&snapshot.path)?;
        }
    }
    remove_empty_dirs(&root.join(".metrics").join("mutate"))?;
    Ok(written)
}

fn parse(source: &str) -> Option<Value> {
    let mut reader = Reader {
        chars: source.chars().collect(),
        at: 0,
    };
    let value = reader.value()?;
    reader.skip();
    (reader.at == reader.chars.len()).then_some(value)
}
struct Reader {
    chars: Vec<char>,
    at: usize,
}
impl Reader {
    fn skip(&mut self) {
        while let Some(ch) = self.chars.get(self.at) {
            if ch.is_whitespace() || *ch == ',' {
                self.at += 1;
            } else if *ch == ';' {
                while self.chars.get(self.at).is_some_and(|ch| *ch != '\n') {
                    self.at += 1;
                }
            } else {
                break;
            }
        }
    }
    fn value(&mut self) -> Option<Value> {
        self.skip();
        let ch = *self.chars.get(self.at)?;
        self.at += 1;
        match ch {
            '"' => {
                let mut value = String::new();
                loop {
                    let ch = *self.chars.get(self.at)?;
                    self.at += 1;
                    if ch == '"' {
                        break;
                    }
                    if ch == '\\' {
                        let escaped = *self.chars.get(self.at)?;
                        self.at += 1;
                        value.push(match escaped {
                            'n' => '\n',
                            't' => '\t',
                            'r' => '\r',
                            ch => ch,
                        });
                    } else {
                        value.push(ch);
                    }
                }
                Some(s(&value))
            }
            '{' => {
                let mut map = Value::Map(Vec::new());
                loop {
                    self.skip();
                    if *self.chars.get(self.at)? == '}' {
                        self.at += 1;
                        return Some(map);
                    }
                    let key = self.value()?;
                    let value = self.value()?;
                    map.assoc(key, value);
                }
            }
            '[' | '(' => {
                let closing = if ch == '[' { ']' } else { ')' };
                let mut values = Vec::new();
                loop {
                    self.skip();
                    if *self.chars.get(self.at)? == closing {
                        self.at += 1;
                        return Some(Value::Vector(values));
                    }
                    values.push(self.value()?);
                }
            }
            '#' => {
                if self.chars.get(self.at) != Some(&'{') {
                    return None;
                }
                self.at += 1;
                let mut values = Vec::new();
                loop {
                    self.skip();
                    if *self.chars.get(self.at)? == '}' {
                        self.at += 1;
                        return Some(Value::Set(values));
                    }
                    let value = self.value()?;
                    if !values.contains(&value) {
                        values.push(value);
                    }
                }
            }
            _ => {
                let keyword = ch == ':';
                let start = if keyword { self.at } else { self.at - 1 };
                while self
                    .chars
                    .get(self.at)
                    .is_some_and(|ch| !" \t\r\n,{}[]()\"\\;".contains(*ch))
                {
                    self.at += 1;
                }
                if self.at == start {
                    return None;
                }
                let token: String = self.chars[start..self.at].iter().collect();
                if keyword {
                    return Some(s(&token));
                }
                Some(match token.as_str() {
                    "nil" => Value::Nil,
                    "true" => Value::Bool(true),
                    "false" => Value::Bool(false),
                    _ => {
                        let digits = token.strip_prefix('-').unwrap_or(&token);
                        if !digits.is_empty() && digits.chars().all(|ch| ch.is_ascii_digit()) {
                            Value::Integer(token.parse().ok()?)
                        } else if let Some((left, right)) = digits.split_once('.') {
                            if !left.is_empty()
                                && !right.is_empty()
                                && left
                                    .chars()
                                    .chain(right.chars())
                                    .all(|ch| ch.is_ascii_digit())
                            {
                                Value::Float(token.parse().ok()?)
                            } else {
                                s(&token)
                            }
                        } else {
                            s(&token)
                        }
                    }
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sites::{Form, Site};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    struct Scratch(PathBuf);
    impl Scratch {
        fn new() -> Self {
            let root = std::env::current_dir()
                .unwrap()
                .join("target")
                .join(format!(
                    "mutator-test-input-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
            fs::create_dir_all(&root).unwrap();
            Self(root)
        }
        fn write(&self, relative: &str, text: &str) {
            let path = self.0.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn site() -> Site {
        Site {
            file: "src/a.rs".into(),
            namespace: "n".into(),
            form_id: "f".into(),
            name: "add".into(),
            line: 1,
            start: 6,
            end: 7,
            original: "+".into(),
            mutant: "-".into(),
            category: "binary".into(),
            mutation_id: "[\"src/a.rs\",\"n\",\"f\",1,7,\"+\",\"-\"]".into(),
        }
    }

    fn form() -> Form {
        Form {
            id: "f".into(),
            namespace: "n".into(),
            name: "add".into(),
            private: false,
            file: "src/a.rs".into(),
            line: 1,
            end_line: 2,
            digest: "form-digest".into(),
            killed: 0,
            survived: 0,
            uncovered: 0,
            sites: 0,
        }
    }

    fn history(input: Option<&str>, scope: Option<&str>) -> History {
        History {
            forms: BTreeMap::from([(
                ("n".into(), "f".into()),
                PriorForm {
                    digest: "form-digest".into(),
                },
            )]),
            outcomes: BTreeMap::from([(site().mutation_id, "survived".into())]),
            test_input: input.map(str::to_string),
            test_input_scope: scope.map(str::to_string),
        }
    }

    fn git(root: &Path, args: &[&str]) {
        let argv: Vec<String> = std::iter::once("git".into())
            .chain(args.iter().map(|a| (*a).to_string()))
            .collect();
        let out = quality_core::process::output(&quality_core::process::Program::Argv(&argv), root)
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
    }

    #[test]
    fn test_input_digest_tracks_command_files_changed_scope_and_git_deletions() {
        let a = Scratch::new();
        let b = Scratch::new();
        a.write("src/a.rs", "fn add() {}\n");
        b.write("src/a.rs", "fn add() {}\n");
        let cmd_a = format!("cargo test {}", a.0.join("src/a.rs").display());
        let cmd_b = format!("cargo test {}", b.0.join("src/a.rs").display());
        assert_eq!(
            test_input_digest(&a.0, &cmd_a).unwrap(),
            test_input_digest(&b.0, &cmd_b).unwrap()
        );

        let base = test_input_digest(&a.0, "cargo test").unwrap();
        assert_ne!(base, test_input_digest(&a.0, "cargo test --lib").unwrap());
        a.write(".agents/worktrees/other/src/a.rs", "ignored\n");
        assert_eq!(base, test_input_digest(&a.0, "cargo test").unwrap());

        let scope = TestInputScope::changed([ChangedInput::changed("src/a.rs")]);
        let scoped = test_input_digest_with(&a.0, "cargo test", &scope).unwrap();
        assert_ne!(base, scoped);
        a.write("README.md", "unrelated");
        assert_eq!(
            scoped,
            test_input_digest_with(&a.0, "cargo test", &scope).unwrap()
        );
        a.write("src/a.rs", "fn add() { todo!() }\n");
        assert_ne!(
            scoped,
            test_input_digest_with(&a.0, "cargo test", &scope).unwrap()
        );

        assert!(
            test_input_digest_with(
                &a.0,
                "cargo test",
                &TestInputScope::Changed(ChangedInputs::default())
            )
            .is_err()
        );
        assert!(
            test_input_digest_with(
                &a.0,
                "cargo test",
                &TestInputScope::changed([ChangedInput::changed("missing.rs")])
            )
            .is_err()
        );
        assert!(
            test_input_digest_with(
                &a.0,
                "cargo test",
                &TestInputScope::changed([ChangedInput::deleted("src/a.rs")])
            )
            .is_err()
        );

        git(&b.0, &["init", "-q"]);
        b.write("del.txt", "v1");
        git(&b.0, &["add", "del.txt"]);
        git(
            &b.0,
            &[
                "-c",
                "user.name=m",
                "-c",
                "user.email=m@x",
                "commit",
                "-q",
                "-m",
                "1",
            ],
        );
        fs::remove_file(b.0.join("del.txt")).unwrap();
        let del_scope = TestInputScope::changed([ChangedInput::deleted("del.txt")]);
        let d1 = test_input_digest_with(&b.0, "cargo test", &del_scope).unwrap();
        b.write("del.txt", "v2");
        git(&b.0, &["add", "del.txt"]);
        git(
            &b.0,
            &[
                "-c",
                "user.name=m",
                "-c",
                "user.email=m@x",
                "commit",
                "-q",
                "-m",
                "2",
            ],
        );
        fs::remove_file(b.0.join("del.txt")).unwrap();
        assert_ne!(
            d1,
            test_input_digest_with(&b.0, "cargo test", &del_scope).unwrap()
        );
    }

    #[test]
    fn reuse_rules_line_filters_and_snapshot_persistence() {
        let sites = [site()];
        let forms = [form()];
        let covered = BTreeMap::from([(sites[0].mutation_id.clone(), true)]);
        let global = TestInputScope::global();
        let same = history(Some("input-1"), Some(global.canonical().as_str()));

        let d = decide(
            &sites,
            &covered,
            &same,
            &forms,
            DecideContext {
                mutate_all: false,
                lines: None,
                test_input: Some("input-1"),
                scope: Some(&global),
            },
        );
        assert_eq!(d[&sites[0].mutation_id].reason, "unchanged-survived");

        let changed = TestInputScope::changed([ChangedInput::changed("src/a.rs")]);
        let d = decide(
            &sites,
            &covered,
            &same,
            &forms,
            DecideContext {
                mutate_all: false,
                lines: None,
                test_input: Some("input-1"),
                scope: Some(&changed),
            },
        );
        assert_eq!(d[&sites[0].mutation_id].reason, "test-input-changed");

        let mut killed = history(None, None);
        killed.outcomes.insert(site().mutation_id, "killed".into());
        let d = decide(
            &sites,
            &covered,
            &killed,
            &forms,
            DecideContext {
                mutate_all: false,
                lines: None,
                test_input: None,
                scope: Some(&global),
            },
        );
        assert_eq!(d[&sites[0].mutation_id].reason, "unchanged-killed");

        let mut new_id = site();
        new_id.mutation_id = "m-new".into();
        let cov_new = BTreeMap::from([("m-new".into(), true)]);
        let d = decide(
            &[new_id],
            &cov_new,
            &same,
            &forms,
            DecideContext {
                mutate_all: false,
                lines: None,
                test_input: None,
                scope: None,
            },
        );
        assert_eq!(d["m-new"].reason, "id-changed");

        let opts = crate::cli::parse(&["--lines".into(), "src/a.rs:1".into()]).unwrap();
        let mut off = site();
        off.line = 2;
        off.mutation_id = "off".into();
        let cov_both = BTreeMap::from([(sites[0].mutation_id.clone(), true), ("off".into(), true)]);
        let d = decide(
            &[site(), off],
            &cov_both,
            &History::default(),
            &[],
            DecideContext {
                mutate_all: false,
                lines: opts.lines.as_ref(),
                test_input: None,
                scope: None,
            },
        );
        assert_eq!(d[&sites[0].mutation_id].action, "executed");
        assert_eq!(d["off"].reason, "line-filter");

        let scratch = Scratch::new();
        let outcomes = BTreeMap::from([(sites[0].mutation_id.clone(), "survived".into())]);
        write_results(
            &scratch.0,
            PublishRequest {
                file_key: "src/a.rs",
                forms: &forms,
                outcomes: &outcomes,
                test_input: Some("digest-42"),
                test_input_scope: Some("global-v1"),
                tested_at: "2026-11-07T12:00:00+00:00",
                isolation: "copy",
            },
        )
        .unwrap();
        let loaded = load_history(&scratch.0, "src/a.rs");
        assert_eq!(loaded.test_input.as_deref(), Some("digest-42"));
        assert_eq!(loaded.test_input_scope.as_deref(), Some("global-v1"));

        write_results(
            &scratch.0,
            PublishRequest {
                file_key: "src/a.rs",
                forms: &forms,
                outcomes: &outcomes,
                test_input: None,
                test_input_scope: Some("global-v1"),
                tested_at: "2026-11-08T12:00:00+00:00",
                isolation: "copy",
            },
        )
        .unwrap();
        let cleared = load_history(&scratch.0, "src/a.rs");
        assert_eq!(cleared.test_input, None);
        assert_eq!(cleared.test_input_scope, None);
    }
}
