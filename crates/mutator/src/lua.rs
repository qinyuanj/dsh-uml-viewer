use crate::copies::{Completed, View};
use crate::sites::Site;
use quality_core::coverage::{Records, read_fresh_lcov};
use quality_core::paths::{relative_posix, resolve};
use quality_core::process::{Program, output};
use quality_core::runners::lua;
use quality_core::serde_json::{self, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

const COLLECTOR: &str = include_str!("../../../embedded-assets/mutator/lua_coverage.lua");
const VERSION: u64 = 2;

pub fn canonical(path: &Path) -> String {
    resolve(path).to_string_lossy().replace('\\', "/")
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Index {
    pub directory: PathBuf,
    pub command: Vec<String>,
    pub specs: BTreeMap<String, f64>,
    pub lines: BTreeMap<String, BTreeMap<usize, BTreeSet<String>>>,
    pub fallback: BTreeMap<String, BTreeSet<usize>>,
    pub hits: BTreeMap<String, BTreeSet<usize>>,
    pub overhead: f64,
    pub seconds: f64,
    pub fresh: bool,
}

impl Index {
    pub fn select(&self, source: &Path, line: usize) -> Option<Vec<String>> {
        let key = canonical(source);
        if self
            .fallback
            .get(&key)
            .is_some_and(|lines| lines.contains(&line))
        {
            return None;
        }
        let found = self.lines.get(&key)?.get(&line)?;
        (!found.is_empty()).then(|| found.iter().cloned().collect())
    }

    pub fn seconds_for(&self, specs: &[String]) -> f64 {
        self.overhead
            + specs
                .iter()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .map(|spec| self.specs.get(spec).copied().unwrap_or_default())
                .sum::<f64>()
    }

    pub fn hits(&self, source: &Path) -> Option<&BTreeSet<usize>> {
        self.hits.get(&canonical(source))
    }

    pub fn covering_first(&self, source: &Path, lines: &[usize]) -> Vec<String> {
        let mut covering = BTreeSet::new();
        for line in lines {
            if let Some(specs) = self.select(source, *line) {
                covering.extend(specs);
            }
        }
        let mut order: Vec<String> = covering.iter().cloned().collect();
        order.extend(
            self.specs
                .keys()
                .filter(|spec| !covering.contains(*spec))
                .cloned(),
        );
        order
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Membership {
    pub specs: BTreeMap<String, f64>,
    pub lines: BTreeMap<String, BTreeMap<usize, BTreeSet<String>>>,
    pub fallback: BTreeMap<String, BTreeSet<usize>>,
    pub unsafe_attribution: bool,
}

pub struct Request<'a> {
    pub root: &'a Path,
    pub module: &'a Path,
    pub sources: &'a [PathBuf],
    pub busted_task: Option<&'a str>,
    pub shards: Option<u32>,
}

fn error(message: impl Into<String>) -> String {
    message.into()
}

fn relative_spec(name: &str, module: &Path) -> Result<String, String> {
    let path = PathBuf::from(name.replace('\\', "/"));
    let path = if path.is_absolute() {
        path
    } else {
        module.join(path)
    };
    let path = resolve(&path);
    let relative = relative_posix(&path, &resolve(module))
        .ok_or_else(|| error("Invalid spec path"))?
        .to_string();
    if relative.is_empty()
        || relative
            .split('/')
            .any(|part| matches!(part, "" | "." | ".."))
        || !path.is_file()
    {
        return Err(error("Invalid spec path"));
    }
    Ok(relative)
}

fn seconds(value: &Value) -> Result<f64, String> {
    match value {
        Value::Number(number) => match number.as_f64() {
            Some(found) if found.is_finite() && found >= 0.0 => Ok(found),
            _ => Err(error("Invalid spec duration")),
        },
        _ => Err(error("Invalid spec duration")),
    }
}

fn line(number: &str) -> Result<usize, String> {
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return Err(error("Invalid coverage line"));
    }
    match number.parse::<usize>() {
        Ok(found) if found > 0 => Ok(found),
        _ => Err(error("Invalid coverage line")),
    }
}

fn object<'a>(
    value: &'a Value,
    message: &str,
) -> Result<&'a serde_json::Map<String, Value>, String> {
    match value {
        Value::Object(fields) => Ok(fields),
        _ => Err(error(message)),
    }
}

pub fn decode(pending: &str, module: &Path) -> Result<Membership, String> {
    let raw: Value =
        serde_json::from_str(pending).map_err(|_| error("Incomplete spec coverage publication"))?;
    let fields = object(&raw, "Incomplete spec coverage publication")?;
    if fields.get("version") != Some(&Value::from(VERSION))
        || fields.get("complete") != Some(&Value::Bool(true))
    {
        return Err(error("Incomplete spec coverage publication"));
    }
    let mut membership = Membership::default();
    for (name, elapsed) in object(
        fields
            .get("specs")
            .ok_or_else(|| error("Invalid spec name"))?,
        "Invalid spec name",
    )?
    .iter()
    {
        let relative = relative_spec(name, module)?;
        let elapsed = seconds(elapsed)?;
        *membership.specs.entry(relative).or_default() += elapsed;
    }
    if membership.specs.is_empty() {
        return Err(error("Busted did not complete any spec files"));
    }
    let source_key = |name: &str| -> Result<String, String> {
        if name.is_empty() {
            return Err(error("Invalid source path"));
        }
        let path = PathBuf::from(name.replace('\\', "/"));
        let located = if path.is_absolute() {
            path
        } else {
            module.join(path)
        };
        Ok(canonical(&located))
    };
    if let Some(covered) = fields.get("lines") {
        for (name, entries) in object(covered, "Invalid coverage mapping")?.iter() {
            let target = membership.lines.entry(source_key(name)?).or_default();
            for (number, members) in object(entries, "Invalid coverage mapping")?.iter() {
                let members = object(members, "Invalid spec membership")?;
                if members.is_empty() {
                    return Err(error("Invalid spec membership"));
                }
                let mut selected = BTreeSet::new();
                for member in members.keys() {
                    let member = relative_spec(member, module)
                        .map_err(|_| error("Invalid spec membership"))?;
                    if !membership.specs.contains_key(&member) {
                        return Err(error("Invalid spec membership"));
                    }
                    selected.insert(member);
                }
                target.entry(line(number)?).or_default().extend(selected);
            }
        }
    }
    if let Some(covered) = fields.get("fallback") {
        for (name, entries) in object(covered, "Invalid cached fallback")?.iter() {
            let target = membership.fallback.entry(source_key(name)?).or_default();
            for (number, hit) in object(entries, "Invalid fallback membership")?.iter() {
                if hit != &Value::Bool(true) {
                    return Err(error("Invalid fallback membership"));
                }
                target.insert(line(number)?);
            }
        }
    }
    let Some(unsafe_attribution) = fields.get("unsafe").and_then(Value::as_bool) else {
        return Err(error("Missing attribution safety state"));
    };
    membership.unsafe_attribution = unsafe_attribution;
    if unsafe_attribution {
        for (name, covered) in &membership.lines {
            membership
                .fallback
                .entry(name.clone())
                .or_default()
                .extend(covered.keys().copied());
        }
    }
    Ok(membership)
}

pub fn merge(parts: Vec<Membership>) -> Membership {
    let mut merged = Membership::default();
    for part in parts {
        for (name, elapsed) in part.specs {
            *merged.specs.entry(name).or_default() += elapsed;
        }
        for (source, lines) in part.lines {
            let target = merged.lines.entry(source).or_default();
            for (number, members) in lines {
                target.entry(number).or_default().extend(members);
            }
        }
        for (source, lines) in part.fallback {
            merged.fallback.entry(source).or_default().extend(lines);
        }
        merged.unsafe_attribution |= part.unsafe_attribution;
    }
    merged
}

fn lua_string(text: &str) -> String {
    let mut equals = "==".to_string();
    while text.contains(&format!("]{equals}]")) {
        equals.push('=');
    }
    format!("[{equals}[{text}]{equals}]")
}

pub fn survivors_first(sites: &mut [Site], outcomes: &BTreeMap<String, String>) {
    sites.sort_by_key(|site| {
        outcomes.get(&site.mutation_id).map(String::as_str) != Some("survived")
    });
}

pub fn plan(_module: &Path, busted_task: Option<&str>) -> Vec<String> {
    let interpreter = lua::interpreter()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| "lua5.4".into());
    let runner = "pcall(require, 'luarocks.loader'); require('busted.runner')({standalone = false}); os.exit(0)";
    let mut command = vec![
        interpreter,
        "-e".into(),
        runner.into(),
        "--".into(),
        "busted".into(),
        "--ignore-lua".into(),
    ];
    if let Some(task) = busted_task {
        command.extend(["--run".into(), task.into()]);
    }
    command
}

const AUTO_SHARD_MIN_BYTES: u64 = 64 * 1024;
const AUTO_SHARD_BYTES_PER_SHARD: u64 = 32 * 1024;

fn explicit_shards(requested: Option<u32>) -> Option<u32> {
    requested.map(|count| count.max(1)).or_else(|| {
        std::env::var("MUTATOR_LUA_SHARDS")
            .ok()
            .and_then(|value| value.trim().parse::<u32>().ok())
            .filter(|count| *count > 0)
    })
}

fn shard_count_for(
    explicit: Option<u32>,
    specs: &[String],
    module: &Path,
    parallelism: usize,
) -> usize {
    let parallelism = parallelism.max(1);
    if specs.is_empty() {
        return 1;
    }
    if let Some(requested) = explicit {
        return (requested as usize).min(specs.len()).max(1);
    }
    let max_shards = parallelism.min(specs.len()).max(1);
    if specs.len() <= 2 || max_shards <= 2 {
        return max_shards;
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
        2
    } else {
        ((total_bytes / AUTO_SHARD_BYTES_PER_SHARD) as usize).clamp(2, max_shards)
    }
}

fn shard_count(explicit: Option<u32>, specs: &[String], module: &Path) -> usize {
    let parallelism = std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(1);
    shard_count_for(explicit, specs, module, parallelism)
}

fn hits_of(records: &Records) -> BTreeMap<String, BTreeSet<usize>> {
    let mut hits: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
    for (source, lines) in records.iter() {
        let key = canonical(Path::new(source));
        let entry = hits.entry(key).or_default();
        for (number, (covered, _total)) in lines.iter() {
            if *covered > 0 {
                entry.insert(*number as usize);
            }
        }
    }
    hits
}

struct ShardPlan {
    part: PathBuf,
    pending: PathBuf,
    argv: Vec<String>,
}

fn build_shard_argv(
    command: &[String],
    collector: &Path,
    pending: &Path,
    config: &Path,
    group: &[String],
    inline_lcov: Option<&Path>,
) -> Result<Vec<String>, String> {
    let mut argv = command.to_vec();
    let Some(entry) = argv.iter().position(|arg| arg == "-e") else {
        return Err(error("Unsupported Busted bootstrap"));
    };
    let marker = "require('busted.runner')";
    let Some(loader) = argv.get(entry + 1).cloned() else {
        return Err(error("Unsupported Busted bootstrap"));
    };
    let Some((before, after)) = loader.split_once(marker) else {
        return Err(error("Unsupported Busted bootstrap"));
    };
    let bootstrap = format!(
        "local mutator_coverage_finish = dofile({})({}); ",
        lua_string(&collector.to_string_lossy()),
        lua_string(&pending.to_string_lossy())
    );
    let Some(ending) = after.strip_suffix("; os.exit(0)") else {
        return Err(error("Unsupported Busted completion"));
    };
    argv[entry + 1] = if let Some(stats) = inline_lcov {
        let save_cwd = "local mutator_coverage_cwd = (function() local ok, lfs = pcall(require, 'lfs'); return ok and lfs.currentdir() or nil end)(); ";
        let convert = format!(
            "local mutator_stats = io.open({}, 'rb'); \
             if mutator_stats then \
               mutator_stats:close(); \
               if mutator_coverage_cwd then \
                 local ok_lfs, lfs = pcall(require, 'lfs'); \
                 if ok_lfs then pcall(lfs.chdir, mutator_coverage_cwd) end \
               end; \
               local ok_lcov, err_lcov = pcall(function() \
                 local r = require('luacov.runner'); \
                 r.configuration = nil; \
                 local c = r.load_config({}); \
                 local real_name = r.real_name; \
                 local windows = package.config:sub(1, 1) == string.char(92); \
                 r.real_name = function(name) \
                   name = real_name(name); \
                   if windows then name = name:gsub(string.char(92), '/') end; \
                   return (name:gsub('^%./', '')) \
                 end; \
                 c.reporter = 'lcov'; \
                 r.run_report(c) \
               end); \
               if not ok_lcov then \
                 io.stderr:write(tostring(err_lcov), '\\n'); \
                 os.exit(1) \
               end \
             end",
            lua_string(&stats.to_string_lossy()),
            lua_string(&config.to_string_lossy()),
        );
        format!(
            "{before}{save_cwd}{bootstrap}{marker}{ending}; mutator_coverage_finish(); {convert}; os.exit(0)"
        )
    } else {
        format!("{before}{bootstrap}{marker}{ending}; mutator_coverage_finish(); os.exit(0)")
    };
    argv.extend([
        "-c".into(),
        format!("--coverage-config-file={}", config.display()),
    ]);
    argv.extend(group.iter().cloned());
    Ok(argv)
}

fn prepare_shard_slot(view: &View, index: usize) -> Result<PathBuf, String> {
    let slot = view.directory.join(format!("shard-{}", index + 1));
    match crate::scratch::private_directory(&slot) {
        Ok(()) => Ok(slot),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists && slot.is_dir() => Ok(slot),
        Err(err) => Err(error(format!(
            "Cannot prepare Lua coverage shard slot: {err}"
        ))),
    }
}

fn run_shard(
    slot: &Path,
    root: &Path,
    module: &Path,
    argv: &[String],
) -> Result<Completed, String> {
    View::reused(slot)
        .run_argv(root, module, argv, None, None)
        .map_err(|err| error(format!("Coverage command failed to start: {err}")))
}

fn shard_project_cwd(slot: &Path, root: &Path, module: &Path) -> PathBuf {
    if let Ok(relative) = module.strip_prefix(root) {
        let copied = slot
            .join("beside")
            .join(crate::slot::Entry::Project.name())
            .join(relative);
        if copied.is_dir() {
            return copied;
        }
    }
    module.to_path_buf()
}

fn build_index(
    module: PathBuf,
    command: Vec<String>,
    membership: Membership,
    report: &Path,
    elapsed: f64,
) -> Result<Index, String> {
    let records = read_fresh_lcov(report, &module).map_err(|err| {
        error(format!(
            "Required LCOV report invalid or unavailable: {}: {err}",
            report.display()
        ))
    })?;
    let hits = hits_of(&records);
    let mut fallback = membership.fallback;
    for (source, covered) in &hits {
        let owned = membership.lines.get(source);
        for number in covered {
            if !owned.is_some_and(|lines| lines.contains_key(number)) {
                fallback.entry(source.clone()).or_default().insert(*number);
            }
        }
    }
    let total: f64 = membership.specs.values().sum();
    Ok(Index {
        directory: module,
        command,
        specs: membership.specs,
        lines: membership.lines,
        fallback,
        hits,
        overhead: (elapsed - total).max(0.0),
        seconds: elapsed,
        fresh: true,
    })
}

pub fn collect(view: &View, request: &Request<'_>) -> Result<Index, String> {
    let root = resolve(request.root);
    let module = resolve(request.module);
    let interpreter = lua::interpreter()
        .ok_or_else(|| error("No Lua 5.4 interpreter (lua5.4 or lua) on PATH for Lua coverage."))?;
    lua::require_cluacov(&interpreter).map_err(|found| found.0)?;
    let scratch = view.lua_coverage_scratch();
    fs::create_dir_all(scratch)
        .map_err(|err| error(format!("Cannot prepare Lua coverage: {err}")))?;
    let collector = scratch.join("lua_coverage.lua");
    fs::write(&collector, COLLECTOR)
        .map_err(|err| error(format!("Cannot prepare Lua coverage: {err}")))?;
    let stats = scratch.join("luacov.stats.out");
    let report = scratch.join("lcov.info");
    let command = plan(&module, request.busted_task);
    let sources = request.sources;
    let explicit = explicit_shards(request.shards);
    let (specs, count) = if explicit == Some(1) {
        (Vec::new(), 1)
    } else {
        let specs = lua::module_specs_for_task(&interpreter, &module, request.busted_task);
        let count = shard_count(explicit, &specs, &module);
        (specs, count)
    };
    if count <= 1 {
        let pending = scratch.join("spec-coverage.pending-1.json");
        let config = scratch.join("luacov.cfg.lua");
        let _ = fs::remove_file(&pending);
        let _ = fs::remove_file(&stats);
        let _ = fs::remove_file(&report);
        fs::write(
            &config,
            lua::lua_coverage_config(&stats, &report, sources, &module),
        )
        .map_err(|err| error(format!("Cannot prepare LuaCov config: {err}")))?;
        let argv = build_shard_argv(&command, &collector, &pending, &config, &[], Some(&stats))?;
        let started = std::time::Instant::now();
        let result = view
            .run_argv(&root, &module, &argv, None, None)
            .map_err(|err| error(format!("Coverage command failed to start: {err}")))?;
        let elapsed = started.elapsed().as_secs_f64();
        eprint!("{}", result.output);
        if result.code != 0 {
            if pending.is_file() {
                return Err(error(format!(
                    "LuaCov LCOV conversion exited {} in {}.",
                    result.code,
                    module.display()
                )));
            }
            return Err(error(format!(
                "Lua tests exited {} in {}.",
                result.code,
                module.display()
            )));
        }
        let text = fs::read_to_string(&pending).map_err(|err| {
            error(format!(
                "Invalid Lua spec coverage in {}: {err}",
                module.display()
            ))
        })?;
        let membership = decode(&text, &module).map_err(|err| {
            error(format!(
                "Invalid Lua spec coverage in {}: {err}",
                module.display()
            ))
        })?;
        if !stats.is_file() {
            return Err(error(format!(
                "Invalid Lua spec coverage in {}: LuaCov stats missing or empty after suite",
                module.display()
            )));
        }
        return build_index(module, command, membership, &report, elapsed);
    }

    let groups = lua::shard_specs(&specs, count, &module);
    let mut shards = Vec::with_capacity(count);
    let mut slots = Vec::with_capacity(count);
    for (index, group) in groups.iter().enumerate() {
        let part = scratch.join(format!("luacov.shard-{}.stats.out", index + 1));
        let config = scratch.join(format!("luacov.shard-{}.cfg.lua", index + 1));
        fs::write(
            &config,
            lua::lua_coverage_config(&part, &report, sources, &module),
        )
        .map_err(|err| error(format!("Cannot prepare LuaCov config: {err}")))?;
        let pending = scratch.join(format!("spec-coverage.pending-{}.json", index + 1));
        let argv = build_shard_argv(&command, &collector, &pending, &config, group, None)?;
        slots.push(prepare_shard_slot(view, index)?);
        shards.push(ShardPlan {
            part,
            pending,
            argv,
        });
    }
    for _ in 0..count {
        eprintln!(
            "+ ({}) Busted in {} coverage shards: {} -e '<busted runner>' -- busted …",
            module.display(),
            count,
            interpreter.display()
        );
    }
    let started = std::time::Instant::now();
    let mut shard_outcomes = Vec::with_capacity(count);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..count)
            .map(|index| {
                let slot = &slots[index];
                let argv = &shards[index].argv;
                let root = &root;
                let module = &module;
                scope.spawn(move || run_shard(slot, root, module, argv))
            })
            .collect();
        for handle in handles {
            let outcome = handle
                .join()
                .unwrap_or_else(|_| Err(error("Lua coverage shard thread panicked")));
            shard_outcomes.push(outcome);
        }
    });
    let elapsed = started.elapsed().as_secs_f64();
    let mut failed = None;
    for (index, outcome) in shard_outcomes.into_iter().enumerate() {
        let result = outcome?;
        eprint!("{}", result.output);
        if result.code != 0 {
            failed = failed.or(Some((result.code, index + 1)));
        }
    }
    if let Some((code, shard)) = failed {
        return Err(error(format!(
            "Lua tests exited {code} in coverage shard {shard} of {count} in {}.",
            module.display()
        )));
    }
    let mut decoded = Vec::with_capacity(count);
    for shard in &shards {
        let text = fs::read_to_string(&shard.pending).map_err(|err| {
            error(format!(
                "Invalid Lua spec coverage in {}: {err}",
                module.display()
            ))
        })?;
        decoded.push(decode(&text, &module).map_err(|err| {
            error(format!(
                "Invalid Lua spec coverage in {}: {err}",
                module.display()
            ))
        })?);
    }
    let membership = merge(decoded);
    let parts: Vec<PathBuf> = shards.into_iter().map(|shard| shard.part).collect();
    lua::merge_stats(&parts, &stats)
        .map_err(|err| error(format!("Cannot sum LuaCov stats: {}", err.0)))?;
    if !stats.is_file() {
        return Err(error(format!(
            "Invalid Lua spec coverage in {}: LuaCov stats missing or empty after suite",
            module.display()
        )));
    }
    let config = scratch.join("luacov.cfg.lua");
    fs::write(
        &config,
        lua::lua_coverage_config(&stats, &report, sources, &module),
    )
    .map_err(|err| error(format!("Cannot prepare LuaCov config: {err}")))?;
    let convert = lua::lua_coverage_commands(&interpreter, &config).1;
    let convert_cwd = shard_project_cwd(&slots[0], &root, &module);
    let result = output(&Program::Argv(&convert), &convert_cwd)
        .map_err(|err| error(format!("Coverage command failed to start: {err}")))?;
    eprint!(
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    if !result.status.success() {
        let code = result.status.code().unwrap_or(1);
        return Err(error(format!(
            "LuaCov LCOV conversion exited {code} in {}.",
            module.display()
        )));
    }
    build_index(module, command, membership, &report, elapsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shard_count_scales_auto_shards_and_preserves_two_spec_default() {
        let dir = std::env::temp_dir().join(format!("mutator-lua-shard-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("spec")).unwrap();
        let make = |prefix: &str, count: usize, size: usize| -> Vec<String> {
            let body = "a".repeat(size);
            (0..count)
                .map(|i| {
                    let rel = format!("spec/{prefix}_{i}_spec.lua");
                    fs::write(dir.join(&rel), &body).unwrap();
                    rel
                })
                .collect()
        };
        let two = make("two", 2, 128);
        assert_eq!(shard_count_for(None, &two, &dir, 12), 2);
        assert_eq!(shard_count_for(Some(1), &two, &dir, 12), 1);
        assert_eq!(shard_count_for(Some(5), &two, &dir, 12), 2);
        let kb96 = make("kb96", 6, (AUTO_SHARD_BYTES_PER_SHARD as usize) / 2);
        assert_eq!(shard_count_for(None, &kb96, &dir, 12), 3);
        let large = make("large", 12, AUTO_SHARD_MIN_BYTES as usize);
        assert_eq!(shard_count_for(None, &large, &dir, 4), 4);
        assert_eq!(shard_count_for(None, &[], &dir, 12), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parallel_shards_match_single_shard_and_keep_root_clean() {
        let Some(interpreter) = lua::interpreter() else {
            return;
        };
        if lua::require_cluacov(&interpreter).is_err() {
            return;
        }
        fn copy(src: &Path, dst: &Path) {
            fs::create_dir_all(dst).unwrap();
            for e in fs::read_dir(src).unwrap() {
                let e = e.unwrap();
                let t = dst.join(e.file_name());
                if e.file_type().unwrap().is_dir() {
                    copy(&e.path(), &t);
                } else {
                    fs::copy(e.path(), t).unwrap();
                }
            }
        }
        let fixture = crate::scratch::Root::new(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        let root = fixture.path().join("project");
        copy(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/mutate/lua/project"),
            &root,
        );
        let source = root.join("src/calc.lua");
        let single_view = View::lua_collection(&root).unwrap();
        let single = collect(
            &single_view,
            &Request {
                root: &root,
                module: &root,
                sources: std::slice::from_ref(&source),
                busted_task: None,
                shards: Some(1),
            },
        )
        .unwrap();
        let parallel_view = View::lua_collection(&root).unwrap();
        let parallel = collect(
            &parallel_view,
            &Request {
                root: &root,
                module: &root,
                sources: std::slice::from_ref(&source),
                busted_task: None,
                shards: Some(2),
            },
        )
        .unwrap();
        assert_eq!(parallel.lines, single.lines);
        assert_eq!(parallel.hits, single.hits);
        assert!(!root.join("lua-coverage").exists());
    }
}
