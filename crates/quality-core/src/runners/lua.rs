use super::typescript::anchor;
use crate::coverage::{Lines, Records, read_fresh_lcov};
use crate::paths::{normcase, relative_posix, resolve};
use crate::process::{Program, output, which};
use crate::runner::{CoverageError, coverage_report};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const LUA_EXCLUDE: &[&str] = &[
    "^/",
    "^%a:",
    "_spec$",
    "^spec/",
    "/spec/",
    "^lua_modules/",
    "^%.luarocks/",
    "^target/",
];
fn error(message: impl Into<String>) -> CoverageError {
    CoverageError(message.into())
}
fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| (*s).to_string()).collect()
}

pub fn modules(root: &Path, files: &[PathBuf]) -> BTreeMap<PathBuf, Vec<PathBuf>> {
    let root = resolve(root);
    let mut memo = BTreeMap::<PathBuf, Option<PathBuf>>::new();
    let mut found = BTreeMap::<PathBuf, Vec<PathBuf>>::new();
    for file in files
        .iter()
        .filter(|file| file.extension().is_some_and(|ext| ext == "lua"))
    {
        let file = resolve(file);
        let mut directory = file.parent().unwrap_or(&file).to_path_buf();
        let mut visited = Vec::new();
        let module = loop {
            if let Some(module) = memo.get(&directory) {
                break module.clone();
            }
            if directory.join(".busted").is_file()
                || fs::read_dir(&directory)
                    .ok()
                    .into_iter()
                    .flatten()
                    .flatten()
                    .any(|entry| {
                        entry
                            .path()
                            .extension()
                            .is_some_and(|ext| ext == "rockspec")
                    })
            {
                break Some(directory.clone());
            }
            if directory == root || directory.parent().is_none() {
                break None;
            }
            visited.push(directory.clone());
            directory = directory.parent().unwrap().to_path_buf();
        };
        for directory in visited {
            memo.insert(directory, module.clone());
        }
        let module = module.unwrap_or_else(|| root.clone());
        found.entry(module).or_default().push(file);
    }
    found
}

const COMBINED_PROBE: &str = "local ver = _VERSION; local cov = ''; if ver == 'Lua 5.4' then pcall(require, 'luarocks.loader'); local ok, v = pcall(require, 'cluacov.version'); if ok and type(v) == 'string' then cov = v end end; io.write(ver, string.char(10), '__CLUACOV__=', cov)";
const CLUACOV_MARKER: &str = "__CLUACOV__=";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ProbeEnv {
    path: Option<OsString>,
    pathext: Option<OsString>,
    lua_path: Option<OsString>,
    lua_cpath: Option<OsString>,
    lua_path_5_4: Option<OsString>,
    lua_cpath_5_4: Option<OsString>,
}

impl ProbeEnv {
    fn current() -> Self {
        Self {
            path: std::env::var_os("PATH"),
            pathext: std::env::var_os("PATHEXT"),
            lua_path: std::env::var_os("LUA_PATH"),
            lua_cpath: std::env::var_os("LUA_CPATH"),
            lua_path_5_4: std::env::var_os("LUA_PATH_5_4"),
            lua_cpath_5_4: std::env::var_os("LUA_CPATH_5_4"),
        }
    }
}

static INTERPRETER_CACHE: OnceLock<Mutex<HashMap<ProbeEnv, Option<PathBuf>>>> = OnceLock::new();
static CLUACOV_CACHE: OnceLock<Mutex<HashMap<(ProbeEnv, PathBuf), String>>> = OnceLock::new();

fn interpreter_cache() -> &'static Mutex<HashMap<ProbeEnv, Option<PathBuf>>> {
    INTERPRETER_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cluacov_cache() -> &'static Mutex<HashMap<(ProbeEnv, PathBuf), String>> {
    CLUACOV_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn parse_combined_probe(stdout: &[u8], success: bool) -> (bool, Option<String>) {
    let text = String::from_utf8_lossy(stdout);
    let mut lines = text.lines();
    let is_5_4 = lines.next().map(str::trim) == Some("Lua 5.4");
    let cluacov = if is_5_4 && success {
        lines
            .next()
            .and_then(|line| line.trim().strip_prefix(CLUACOV_MARKER))
            .map(|version| version.trim().to_string())
    } else {
        None
    };
    (is_5_4, cluacov)
}

pub fn interpreter() -> Option<PathBuf> {
    let env = ProbeEnv::current();
    if let Some(cached) = interpreter_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&env)
        .cloned()
    {
        return cached;
    }
    let cwd = std::env::current_dir().ok()?;
    let found = ["lua5.4", "lua"].iter().find_map(|name| {
        let path = which(name)?;
        let argv = strings(&[path.to_str()?, "-e", COMBINED_PROBE]);
        let probe = output(&Program::Argv(&argv), &cwd).ok()?;
        let (is_5_4, cluacov) = parse_combined_probe(&probe.stdout, probe.status.success());
        if !is_5_4 {
            return None;
        }
        let resolved = resolve(&path);
        if let Some(version) = cluacov {
            cluacov_cache()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert((env.clone(), resolved.clone()), version);
        }
        Some(resolved)
    });
    interpreter_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(env, found.clone());
    found
}

pub fn require_cluacov(lua: &Path) -> Result<(), CoverageError> {
    let env = ProbeEnv::current();
    let key = (env, resolve(lua));
    let found = if let Some(cached) = cluacov_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
        .cloned()
    {
        cached
    } else {
        let code = "pcall(require, 'luarocks.loader'); local ok, v = pcall(require, 'cluacov.version'); if ok and type(v) == 'string' then io.write(v) end";
        let argv = strings(&[lua.to_str().unwrap_or("lua"), "-e", code]);
        let version = output(
            &Program::Argv(&argv),
            &std::env::current_dir().unwrap_or_default(),
        )
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .unwrap_or_default();
        cluacov_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, version.clone());
        version
    };
    if found != "1.0.0" {
        return Err(error(format!(
            "Lua coverage requires cluacov 1.0.0 for {} ({}): luarocks --lua-version=5.4 install cluacov 1.0.0-1",
            lua.display(),
            if found.is_empty() {
                "not installed".into()
            } else {
                format!("found {found}")
            }
        )));
    }
    Ok(())
}

fn lua_string(text: &str) -> String {
    let mut equals = "==".to_string();
    while text.contains(&format!("]{equals}]")) {
        equals.push('=');
    }
    format!("[{equals}[{text}]{equals}]")
}

fn include_pattern(path: &str) -> [String; 2] {
    let stem = path.strip_suffix(".lua").unwrap_or(path);
    let escaped: String = stem
        .chars()
        .flat_map(|c| {
            if "\\^$()%.[]*+-?".contains(c) {
                vec!['%', c]
            } else {
                vec![c]
            }
        })
        .collect();
    [format!("^{escaped}$"), format!("^%./{escaped}$")]
}

pub fn lua_coverage_config(
    stats: &Path,
    report: &Path,
    files: &[PathBuf],
    module: &Path,
) -> String {
    let selected: BTreeSet<String> = files
        .iter()
        .filter_map(|file| relative_posix(&resolve(file), module))
        .collect();
    let items = |values: Vec<String>| {
        values
            .iter()
            .map(|s| lua_string(s))
            .collect::<Vec<_>>()
            .join(", ")
    };
    format!(
        "return {{\n  statsfile = {},\n  reportfile = {},\n  includeuntestedfiles = {{{}}},\n  include = {{{}}},\n  exclude = {{{}}},\n}}\n",
        lua_string(&stats.to_string_lossy()),
        lua_string(&report.to_string_lossy()),
        items(selected.iter().cloned().collect()),
        items(
            selected
                .iter()
                .flat_map(|path| include_pattern(path))
                .collect()
        ),
        items(LUA_EXCLUDE.iter().map(|s| (*s).to_string()).collect())
    )
}

const LOADER: &str = "pcall(require, 'luarocks.loader'); ";
const LCOV_FAILED_MARKER: &str = "__UML_LUACOV_LCOV_FAILED__";

pub fn lua_coverage_commands(lua: &Path, config: &Path) -> (Vec<String>, Vec<String>) {
    let binary = lua.to_string_lossy();
    let run = format!("{LOADER}require('busted.runner')({{standalone = false}}); os.exit(0)");
    let convert = format!(
        "{LOADER}local r = require('luacov.runner'); local c = r.load_config(arg[1]); local real_name = r.real_name; local windows = package.config:sub(1, 1) == string.char(92); r.real_name = function(name) name = real_name(name); if windows then name = name:gsub(string.char(92), '/') end; return (name:gsub('^%./', '')) end; c.reporter = 'lcov'; r.run_report(c); os.exit(0)"
    );
    (
        vec![
            binary.to_string(),
            "-e".into(),
            run,
            "--".into(),
            "busted".into(),
            "--ignore-lua".into(),
            "-c".into(),
            format!("--coverage-config-file={}", config.display()),
        ],
        vec![
            binary.to_string(),
            "-e".into(),
            convert,
            "--".into(),
            "luacov".into(),
            config.to_string_lossy().into_owned(),
        ],
    )
}

fn lua_combined_coverage_command(lua: &Path, config: &Path) -> Vec<String> {
    let binary = lua.to_string_lossy();
    let config_lua = lua_string(&config.to_string_lossy());
    let script = format!(
        "{LOADER}\
        local ok_path, path = pcall(require, 'pl.path'); \
        local start_dir = ok_path and path.currentdir() or nil; \
        require('busted.runner')({{standalone = false}}); \
        local r = require('luacov.runner'); \
        r.shutdown(); \
        r.paused = true; \
        local c = r.load_config({config_lua}); \
        local f = io.open(c.statsfile, 'rb'); \
        if not f then os.exit(0) end; \
        f:close(); \
        if start_dir then path.chdir(start_dir) end; \
        local real_name = r.real_name; \
        local windows = package.config:sub(1, 1) == string.char(92); \
        r.real_name = function(name) name = real_name(name); if windows then name = name:gsub(string.char(92), '/') end; return (name:gsub('^%./', '')) end; \
        c.reporter = 'lcov'; \
        local prev_exit = os.exit; \
        os.exit = function(code, ...) if code ~= nil and code ~= 0 and code ~= true then io.stderr:write('{LCOV_FAILED_MARKER}', string.char(10)) end; return prev_exit(code, ...) end; \
        local ok, err = pcall(r.run_report, c); \
        if not ok then io.stderr:write(tostring(err), string.char(10), '{LCOV_FAILED_MARKER}', string.char(10)); prev_exit(1) end; \
        prev_exit(0)"
    );
    vec![
        binary.to_string(),
        "-e".into(),
        script,
        "--".into(),
        "busted".into(),
        "--ignore-lua".into(),
        "-c".into(),
        format!("--coverage-config-file={}", config.display()),
    ]
}

fn strip_lcov_marker(stderr: &[u8]) -> (bool, String) {
    let text = String::from_utf8_lossy(stderr);
    let mut found = false;
    let mut cleaned = String::with_capacity(text.len());
    for chunk in text.split_inclusive('\n') {
        if chunk.trim_end_matches(['\r', '\n']) == LCOV_FAILED_MARKER {
            found = true;
            continue;
        }
        cleaned.push_str(chunk);
    }
    (found, cleaned)
}

const SPECS: &str = "pcall(require, 'luarocks.loader'); local options = require('pl.tablex').update(require('busted.options'), {standalone = false}); local args = assert(require('busted.modules.cli')(options):parse({'--ignore-lua'})); local path = require('pl.path'); assert(path.chdir(path.normpath(args.directory))); local _, _, list = require('busted.modules.test_file_loader')(require('busted.core')(), args.loaders); for _, file in ipairs(list(args.ROOT, args.pattern, {excludes = args['exclude-pattern'], recursive = args.recursive})) do io.write(file, string.char(10)) end";

pub fn module_specs(lua: &Path, module: &Path) -> Vec<String> {
    module_specs_for_task(lua, module, None)
}

pub fn module_specs_for_task(lua: &Path, module: &Path, task: Option<&str>) -> Vec<String> {
    let script = match task {
        Some(task) => SPECS.replacen(
            "{'--ignore-lua'}",
            &format!("{{'--ignore-lua', '--run', {}}}", lua_string(task)),
            1,
        ),
        None => SPECS.to_string(),
    };
    let argv = strings(&[lua.to_str().unwrap_or("lua"), "-e", &script]);
    match output(&Program::Argv(&argv), module) {
        Ok(output) if output.status.success() => String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect(),
        output => {
            eprintln!(
                "Cannot list Busted spec files in {}; running one coverage shard.\n{}",
                module.display(),
                output
                    .map(|o| String::from_utf8_lossy(&o.stderr).into_owned())
                    .unwrap_or_default()
            );
            Vec::new()
        }
    }
}

pub fn shard_specs(specs: &[String], count: usize, module: &Path) -> Vec<Vec<String>> {
    let mut result = vec![Vec::new(); count];
    let mut loads = vec![0_u64; count];
    let order: BTreeMap<&str, usize> = specs
        .iter()
        .enumerate()
        .map(|(i, s)| (s.as_str(), i))
        .collect();
    let mut sorted: Vec<&String> = specs.iter().collect();
    sorted.sort_by_key(|s| {
        (
            std::cmp::Reverse(fs::metadata(module.join(s)).map(|m| m.len()).unwrap_or(0)),
            order[s.as_str()],
        )
    });
    for spec in sorted {
        let lightest = (0..count).min_by_key(|i| (loads[*i], *i)).unwrap();
        let size = fs::metadata(module.join(spec))
            .map(|m| m.len())
            .unwrap_or(0);
        result[lightest].push(spec.clone());
        loads[lightest] += size;
    }
    for shard in &mut result {
        shard.sort_by_key(|s| order[s.as_str()]);
    }
    result
}

pub fn merge_stats(parts: &[PathBuf], target: &Path) -> Result<(), CoverageError> {
    merge_stats_in(parts, target, None)
}

fn merge_stats_in(
    parts: &[PathBuf],
    target: &Path,
    module: Option<&Path>,
) -> Result<(), CoverageError> {
    let failure = |detail: String| {
        error(match module {
            Some(module) => format!("Cannot sum LuaCov stats in {}: {detail}", module.display()),
            None => format!("Cannot sum LuaCov stats: {detail}"),
        })
    };
    let mut merged = BTreeMap::<Vec<u8>, Vec<u64>>::new();
    for part in parts {
        let bytes = fs::read(part).map_err(|e| failure(format!("{e}")))?;
        // LuaCov writes CRLF in Windows text mode. Strip the terminator from
        // both the source name and the count line without changing their bytes.
        let lines: Vec<&[u8]> = bytes
            .split(|b| *b == b'\n')
            .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
            .collect();
        for pair in lines.chunks(2) {
            if pair.len() != 2 {
                continue;
            }
            let name = pair[0]
                .splitn(2, |b| *b == b':')
                .nth(1)
                .unwrap_or_default()
                .to_vec();
            let hits = merged.entry(name).or_default();
            for (index, count) in pair[1]
                .split(|b| *b == b' ')
                .filter(|s| !s.is_empty())
                .enumerate()
            {
                if hits.len() == index {
                    hits.push(0);
                }
                hits[index] += std::str::from_utf8(count)
                    .ok()
                    .and_then(|s| s.parse::<u64>().ok())
                    .ok_or_else(|| failure("invalid hit count".to_string()))?;
            }
        }
    }
    let mut bytes = Vec::new();
    for (name, hits) in merged {
        bytes.extend(format!("{}:{}\n", hits.len(), String::from_utf8_lossy(&name)).as_bytes());
        for hit in hits {
            bytes.extend(format!("{hit} ").as_bytes());
        }
        bytes.push(b'\n');
    }
    fs::write(target, bytes).map_err(|e| failure(format!("{e}")))
}

fn zero_hit_records(selected: &[PathBuf], reported: &Records) -> Result<Records, CoverageError> {
    let known: BTreeSet<String> = reported
        .iter()
        .map(|(name, _)| normcase(Path::new(name)))
        .collect();
    let mut records = Records::default();
    for path in selected {
        let resolved = resolve(path);
        if known.contains(&normcase(&resolved)) {
            continue;
        }
        let bytes = fs::read(&resolved).map_err(|e| {
            error(format!(
                "Cannot read selected Lua source {}: {e}",
                resolved.display()
            ))
        })?;
        let lines: Lines = (1..=physical_lines(&bytes))
            .map(|line| (line, (0, 1)))
            .collect();
        records.insert(resolved.to_string_lossy().into_owned(), lines);
    }
    Ok(records)
}

fn physical_lines(bytes: &[u8]) -> u64 {
    let mut lines = 0;
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        index += 1;
        if line_break(byte) {
            if byte == b'\r' && bytes.get(index) == Some(&b'\n') {
                index += 1;
            }
            lines += 1;
        }
    }
    if bytes.last().is_some_and(|byte| !line_break(*byte)) {
        lines += 1;
    }
    lines
}

fn line_break(byte: u8) -> bool {
    matches!(
        byte,
        b'\n' | b'\r' | 0x0b | 0x0c | 0x1c | 0x1d | 0x1e | 0x85
    )
}

const AUTO_SHARD_MIN_BYTES: u64 = 64 * 1024;
const AUTO_SHARD_SPECS_PER_SHARD: usize = 4;
const AUTO_SHARD_BYTES_PER_SHARD: u64 = 32 * 1024;

#[derive(Clone, Copy)]
enum ShardMode {
    Explicit(u32),
    Auto { max_shards: usize },
}

#[derive(Default)]
struct ModuleLogs {
    stdout: Vec<u8>,
    stderr: String,
}

impl ModuleLogs {
    fn replay(&self) {
        if !self.stdout.is_empty() {
            print!("{}", String::from_utf8_lossy(&self.stdout));
        }
        if !self.stderr.is_empty() {
            eprint!("{}", self.stderr);
        }
    }
}

fn auto_shard_count(specs: &[String], module: &Path, max_shards: usize) -> usize {
    if max_shards <= 1 || specs.len() < 2 {
        return 1;
    }
    let total_bytes: u64 = specs
        .iter()
        .map(|spec| {
            fs::metadata(module.join(spec))
                .map(|m| m.len())
                .unwrap_or(0)
        })
        .sum();
    if total_bytes < AUTO_SHARD_MIN_BYTES {
        return 1;
    }
    let by_count = (specs.len() / AUTO_SHARD_SPECS_PER_SHARD).max(1);
    let by_size = (total_bytes / AUTO_SHARD_BYTES_PER_SHARD) as usize;
    by_count.max(by_size).min(specs.len()).min(max_shards)
}

fn module_may_shard(module: &Path) -> bool {
    if let Ok(text) = fs::read_to_string(module.join(".busted"))
        && (text.contains("ROOT") || text.contains("pattern") || text.contains("directory"))
    {
        return true;
    }
    let mut spec_count = 0usize;
    let mut total_bytes = 0u64;
    let mut stack = vec![module.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                return true;
            }
            let name = entry.file_name();
            if file_type.is_dir() {
                if matches!(
                    name.to_str(),
                    Some(
                        "target"
                            | "lua_modules"
                            | ".luarocks"
                            | ".git"
                            | "node_modules"
                            | "coverage"
                            | ".metrics"
                    )
                ) {
                    continue;
                }
                stack.push(entry.path());
            } else if file_type.is_file() && name.to_str().is_some_and(|n| n.ends_with("_spec.lua"))
            {
                spec_count += 1;
                total_bytes += entry.metadata().map(|m| m.len()).unwrap_or(0);
                if spec_count >= 2 && total_bytes >= AUTO_SHARD_MIN_BYTES {
                    return true;
                }
            }
        }
    }
    false
}

fn remove_shard_artifacts(directory: &Path) -> Result<(), CoverageError> {
    let leftovers: Vec<PathBuf> = fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("luacov.shard-"))
        })
        .collect();
    for path in leftovers {
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(error(format!(
                    "Cannot invalidate managed coverage artifact: {e}"
                )));
            }
        }
    }
    Ok(())
}

fn run_single_shard(
    lua: &Path,
    module: &Path,
    stats: &Path,
    report: &Path,
    cfg: &Path,
    logs: &mut ModuleLogs,
) -> Result<(), CoverageError> {
    let combined = lua_combined_coverage_command(lua, cfg);
    let program = Program::Argv(&combined);
    let _ = writeln!(
        logs.stderr,
        "+ ({}) {}",
        module.display(),
        program.display()
    );
    let run_output = match output(&program, module) {
        Ok(out) => out,
        Err(e) => {
            let _ = writeln!(logs.stderr, "Coverage command failed to start: {e}");
            return Err(error(format!(
                "Lua tests exited 127 in {}.",
                module.display()
            )));
        }
    };
    logs.stdout.extend_from_slice(&run_output.stdout);
    let (lcov_failed, cleaned_stderr) = strip_lcov_marker(&run_output.stderr);
    logs.stderr.push_str(&cleaned_stderr);
    if !run_output.status.success() {
        let code = run_output.status.code().unwrap_or(1);
        if lcov_failed {
            return Err(error(format!(
                "LuaCov LCOV conversion exited {code} in {}.",
                module.display()
            )));
        }
        return Err(error(format!(
            "Lua tests exited {code} in {}.",
            module.display()
        )));
    }
    if !stats.is_file() {
        return Err(error(format!(
            "LuaCov stats missing after Lua tests in {}: {}",
            module.display(),
            stats.display()
        )));
    }
    if !report.is_file() {
        return Err(error(format!(
            "LuaCov LCOV report missing after conversion in {}: {}",
            module.display(),
            report.display()
        )));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_sharded(
    lua: &Path,
    module: &Path,
    selected: &[PathBuf],
    specs: &[String],
    count: usize,
    stats: &Path,
    report: &Path,
    cfg: &Path,
    logs: &mut ModuleLogs,
) -> Result<(), CoverageError> {
    let report_dir = report.parent().unwrap();
    let groups = shard_specs(specs, count, module);
    let mut parts = Vec::with_capacity(count);
    let mut commands = Vec::with_capacity(count);
    for (index, group) in groups.iter().enumerate() {
        let part = report_dir.join(format!("luacov.shard-{}.stats.out", index + 1));
        let config_path = report_dir.join(format!("luacov.shard-{}.cfg.lua", index + 1));
        fs::write(
            &config_path,
            lua_coverage_config(&part, report, selected, module),
        )
        .map_err(|e| error(format!("Cannot prepare LuaCov config: {e}")))?;
        let mut command = lua_coverage_commands(lua, &config_path).0;
        command.extend(group.clone());
        let _ = writeln!(
            logs.stderr,
            "+ ({}) Busted in {} coverage shards: {} -e '<busted runner>' -- busted …",
            module.display(),
            count,
            lua.display()
        );
        parts.push(part);
        commands.push(command);
    }
    let shard_results: Vec<std::io::Result<std::process::Output>> = std::thread::scope(|scope| {
        let handles: Vec<_> = commands
            .iter()
            .map(|command| scope.spawn(move || output(&Program::Argv(command), module)))
            .collect();
        handles
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|_| Err(std::io::Error::other("Lua shard worker panicked")))
            })
            .collect()
    });
    let mut outputs = Vec::with_capacity(count);
    for result in shard_results {
        match result {
            Ok(out) => outputs.push(out),
            Err(e) => {
                let _ = remove_shard_artifacts(report_dir);
                return Err(error(format!("Coverage command failed to start: {e}")));
            }
        }
    }
    let mut exit = 0;
    let mut failed_shard = 0;
    for (index, out) in outputs.iter().enumerate() {
        logs.stdout.extend_from_slice(&out.stdout);
        logs.stderr.push_str(&String::from_utf8_lossy(&out.stderr));
        if !out.status.success() {
            exit = out.status.code().unwrap_or(1);
            failed_shard = index + 1;
        }
    }
    if exit != 0 {
        for path in &parts {
            let _ = fs::remove_file(path);
        }
        remove_shard_artifacts(report_dir)?;
        return Err(error(format!(
            "Lua tests exited {exit} in coverage shard {failed_shard} of {count} in {}.",
            module.display()
        )));
    }
    for part in &parts {
        if !part.is_file() {
            return Err(error(format!(
                "LuaCov stats missing after Lua tests in {}: {}",
                module.display(),
                part.display()
            )));
        }
    }
    merge_stats_in(&parts, stats, Some(module))?;
    remove_shard_artifacts(report_dir)?;
    if !stats.is_file() {
        return Err(error(format!(
            "LuaCov stats missing after Lua tests in {}: {}",
            module.display(),
            stats.display()
        )));
    }
    let lcov = lua_coverage_commands(lua, cfg).1;
    let program = Program::Argv(&lcov);
    let _ = writeln!(
        logs.stderr,
        "+ ({}) {}",
        module.display(),
        program.display()
    );
    let lcov_output = match output(&program, module) {
        Ok(out) => out,
        Err(e) => {
            let _ = writeln!(logs.stderr, "Coverage command failed to start: {e}");
            return Err(error(format!(
                "LuaCov LCOV conversion exited 127 in {}.",
                module.display()
            )));
        }
    };
    logs.stdout.extend_from_slice(&lcov_output.stdout);
    logs.stderr
        .push_str(&String::from_utf8_lossy(&lcov_output.stderr));
    if !lcov_output.status.success() {
        let code = lcov_output.status.code().unwrap_or(1);
        return Err(error(format!(
            "LuaCov LCOV conversion exited {code} in {}.",
            module.display()
        )));
    }
    if !report.is_file() {
        return Err(error(format!(
            "LuaCov LCOV report missing after conversion in {}: {}",
            module.display(),
            report.display()
        )));
    }
    Ok(())
}

fn prepare_module(
    lua: &Path,
    module: &Path,
    report: &Path,
    selected: &[PathBuf],
    shard_mode: ShardMode,
) -> (ModuleLogs, Result<Records, CoverageError>) {
    let mut logs = ModuleLogs::default();
    let result = (|| {
        let report_dir = report.parent().unwrap();
        let stats = report_dir.join("luacov.stats.out");
        let cfg = report_dir.join("luacov.cfg.lua");
        fs::create_dir_all(report_dir)
            .map_err(|e| error(format!("Cannot prepare LuaCov config: {e}")))?;
        fs::write(&cfg, lua_coverage_config(&stats, report, selected, module))
            .map_err(|e| error(format!("Cannot prepare LuaCov config: {e}")))?;
        let (specs, count) = match shard_mode {
            ShardMode::Explicit(requested) if requested > 1 => {
                let specs = module_specs(lua, module);
                let count = (requested as usize).min(specs.len());
                (specs, count)
            }
            ShardMode::Explicit(_) => (Vec::new(), 1),
            ShardMode::Auto { max_shards } if max_shards > 1 && module_may_shard(module) => {
                let specs = module_specs(lua, module);
                let count = auto_shard_count(&specs, module, max_shards);
                (specs, count)
            }
            ShardMode::Auto { .. } => (Vec::new(), 1),
        };
        if count > 1 {
            run_sharded(
                lua, module, selected, &specs, count, &stats, report, &cfg, &mut logs,
            )?;
        } else {
            run_single_shard(lua, module, &stats, report, &cfg, &mut logs)?;
        }
        anchor(report, module).map_err(|e| {
            error(format!(
                "LuaCov LCOV normalization failed in {}: {e}",
                module.display()
            ))
        })?;
        read_fresh_lcov(report, module).map_err(|e| {
            error(format!(
                "Required LCOV report invalid or unavailable: {}: {e}",
                report.display()
            ))
        })
    })();
    (logs, result)
}

fn prepare(
    root: &Path,
    files: &[PathBuf],
    shards: Option<u32>,
) -> Result<Option<Records>, CoverageError> {
    let modules = modules(root, files);
    if modules.is_empty() {
        return Ok(None);
    }
    let reports: Vec<(PathBuf, PathBuf)> = modules
        .keys()
        .map(|module| (module.clone(), coverage_report(root, module, "lua")))
        .collect();
    let unique: BTreeSet<&PathBuf> = reports.iter().map(|(_, report)| report).collect();
    if unique.len() != reports.len() {
        return Err(error("Lua modules have colliding managed report paths."));
    }
    for (_, report) in &reports {
        let mut artifacts = vec![
            report.clone(),
            report.parent().unwrap().join("luacov.stats.out"),
        ];
        if let Ok(entries) = fs::read_dir(report.parent().unwrap()) {
            artifacts.extend(entries.flatten().map(|e| e.path()).filter(|p| {
                p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("luacov.shard-"))
            }));
        }
        for path in artifacts {
            match fs::remove_file(path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    return Err(error(format!(
                        "Cannot invalidate managed coverage artifact: {e}"
                    )));
                }
            }
        }
    }
    let lua = interpreter()
        .ok_or_else(|| error("No Lua 5.4 interpreter (lua5.4 or lua) on PATH for Lua coverage."))?;
    require_cluacov(&lua)?;
    let shard_mode = match shards {
        Some(requested) => ShardMode::Explicit(requested),
        None => {
            let parallelism = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1);
            ShardMode::Auto {
                max_shards: (parallelism / reports.len()).max(1),
            }
        }
    };
    let outcomes: Vec<(&PathBuf, ModuleLogs, Result<Records, CoverageError>)> = if reports.len()
        <= 1
    {
        reports
            .iter()
            .map(|(module, report)| {
                let (logs, result) =
                    prepare_module(&lua, module, report, &modules[module], shard_mode);
                (module, logs, result)
            })
            .collect()
    } else {
        std::thread::scope(|scope| {
            let handles: Vec<_> = reports
                .iter()
                .map(|(module, report)| {
                    let lua = &lua;
                    let selected = &modules[module];
                    let handle = scope
                        .spawn(move || prepare_module(lua, module, report, selected, shard_mode));
                    (module, handle)
                })
                .collect();
            handles
                .into_iter()
                .map(|(module, handle)| {
                    let (logs, result) = handle.join().unwrap_or_else(|_| {
                        (
                            ModuleLogs::default(),
                            Err(error("Lua coverage worker panicked.")),
                        )
                    });
                    (module, logs, result)
                })
                .collect()
        })
    };
    for (_, logs, _) in &outcomes {
        logs.replay();
    }
    let mut records = Records::default();
    for (module, _, result) in outcomes {
        records.update(result?);
        records.update(zero_hit_records(&modules[module], &records)?);
    }
    Ok(Some(records))
}

pub fn cover(
    root: &Path,
    files: &[PathBuf],
    shards: Option<u32>,
) -> Result<Option<Records>, CoverageError> {
    prepare(root, files, shards)
}

#[cfg(test)]
mod tests {
    use super::{
        AUTO_SHARD_MIN_BYTES, LCOV_FAILED_MARKER, ProbeEnv, auto_shard_count,
        lua_combined_coverage_command, lua_coverage_commands, module_may_shard,
        parse_combined_probe, physical_lines, strip_lcov_marker,
    };
    use std::ffi::OsString;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn scratch_dir(label: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "quality-core-lua-test-{label}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn physical_lines_counts_pythons_bytes_splitlines() {
        assert_eq!(physical_lines(b""), 0);
        assert_eq!(physical_lines(b"a"), 1);
        assert_eq!(physical_lines(b"a\n"), 1);
        assert_eq!(physical_lines(b"\n"), 1);
        assert_eq!(physical_lines(b"a\n\n"), 2);
        assert_eq!(physical_lines(b"a\r\nb"), 2);
        assert_eq!(physical_lines("a\u{0b}b".as_bytes()), 2);
        assert_eq!(physical_lines("a\u{0c}b".as_bytes()), 2);
        assert_eq!(physical_lines("a\u{1c}b".as_bytes()), 2);
        assert_eq!(physical_lines("a\u{1d}b".as_bytes()), 2);
        assert_eq!(physical_lines("a\u{1e}b".as_bytes()), 2);
        assert_eq!(physical_lines("a\u{85}b".as_bytes()), 2);
        // U+2028 is not a bytes.splitlines break: its UTF-8 bytes stay one line.
        assert_eq!(physical_lines("a\u{2028}b".as_bytes()), 1);
    }

    #[test]
    fn parse_combined_probe_extracts_version_and_cluacov() {
        assert_eq!(
            parse_combined_probe(b"Lua 5.4\n__CLUACOV__=1.0.0", true),
            (true, Some("1.0.0".to_string()))
        );
        assert_eq!(
            parse_combined_probe(b"Lua 5.4\r\n__CLUACOV__=\r\n", true),
            (true, Some(String::new()))
        );
        assert_eq!(
            parse_combined_probe(b"Lua 5.3\n__CLUACOV__=1.0.0", true),
            (false, None)
        );
        // A stub that only prints Lua 5.4 does not falsely cache cluacov.
        assert_eq!(parse_combined_probe(b"Lua 5.4\n", true), (true, None));
        assert_eq!(
            parse_combined_probe(b"Lua 5.4\n__CLUACOV__=1.0.0", false),
            (true, None)
        );
    }

    #[test]
    fn strip_lcov_marker_detects_and_removes_only_sentinel_line() {
        let (found, cleaned) = strip_lcov_marker(b"plain warning\n");
        assert!(!found);
        assert_eq!(cleaned, "plain warning\n");

        let raw = format!("error line\r\n{LCOV_FAILED_MARKER}\r\nafter\n");
        let (found, cleaned) = strip_lcov_marker(raw.as_bytes());
        assert!(found);
        assert_eq!(cleaned, "error line\r\nafter\n");
    }

    #[test]
    fn auto_shard_count_avoids_sharding_small_suites_and_scales_large_ones() {
        let dir = scratch_dir("auto-shards");
        let mut small_specs = Vec::new();
        for i in 0..12 {
            let rel = format!("spec/mod_{i}_spec.lua");
            let full = dir.join(&rel);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(&full, "it('fast', function() assert.is_true(true) end)\n").unwrap();
            small_specs.push(rel);
        }
        // 12 tiny specs stay on 1 shard when shards is auto.
        assert_eq!(auto_shard_count(&small_specs, &dir, 12), 1);
        assert!(!module_may_shard(&dir));

        // Large spec suite scales up cleanly and respects max_shards.
        let mut heavy_specs = Vec::new();
        let body = "x".repeat((AUTO_SHARD_MIN_BYTES as usize) / 4);
        for i in 0..16 {
            let rel = format!("spec/heavy_{i}_spec.lua");
            fs::write(dir.join(&rel), &body).unwrap();
            heavy_specs.push(rel);
        }
        assert!(module_may_shard(&dir));
        assert_eq!(auto_shard_count(&heavy_specs, &dir, 12), 8);
        assert_eq!(auto_shard_count(&heavy_specs, &dir, 4), 4);
        assert_eq!(auto_shard_count(&heavy_specs[..1], &dir, 12), 1);
        assert_eq!(auto_shard_count(&heavy_specs, &dir, 1), 1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn module_may_shard_falls_back_to_probe_for_custom_busted_config() {
        let dir = scratch_dir("custom-busted");
        fs::write(
            dir.join(".busted"),
            "return { default = { ROOT = { 'tests' } } }\n",
        )
        .unwrap();
        assert!(module_may_shard(&dir));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn probe_env_distinguishes_lua_and_path_variables() {
        let base = ProbeEnv {
            path: Some(OsString::from("/bin")),
            pathext: Some(OsString::from(".EXE")),
            lua_path: None,
            lua_cpath: None,
            lua_path_5_4: None,
            lua_cpath_5_4: None,
        };
        let mut diff_path = base.clone();
        diff_path.path = Some(OsString::from("/other"));
        let mut diff_lua = base.clone();
        diff_lua.lua_path_5_4 = Some(OsString::from("custom/?.lua"));
        assert_ne!(base, diff_path);
        assert_ne!(base, diff_lua);
    }

    #[test]
    fn coverage_commands_keep_separate_pair_and_build_combined_command() {
        let lua = Path::new("/usr/bin/lua5.4");
        let cfg = Path::new("/tmp/luacov.cfg.lua");
        let (run, lcov) = lua_coverage_commands(lua, cfg);
        assert_eq!(run[0], "/usr/bin/lua5.4");
        assert!(run[2].contains("busted.runner"));
        assert_eq!(lcov[0], "/usr/bin/lua5.4");
        assert!(lcov[2].contains("luacov.runner"));

        let combined = lua_combined_coverage_command(lua, cfg);
        assert_eq!(combined[0], "/usr/bin/lua5.4");
        assert!(combined[2].contains("busted.runner"));
        assert!(combined[2].contains("luacov.runner"));
        assert!(combined[2].contains("r.shutdown()"));
        assert!(combined[2].contains("r.run_report"));
    }
}
