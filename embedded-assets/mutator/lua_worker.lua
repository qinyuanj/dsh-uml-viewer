-- Persistent Busted worker for mutator on Windows.
-- Boots LuaRocks/Busted/Penlight/Luassert/Say/dkjson and parses .busted once,
-- then executes one JSON request per line on stdin and writes one prefixed JSON
-- verdict per line on stdout.

local proto_in = io.stdin
local proto_out = io.stdout
local proto_err = io.stderr
local PROTO_PREFIX = "__MUTATOR_LUA_WORKER__:"

local real_io_open = io.open
local real_io_output = io.output
local real_io_lines = io.lines
local real_io_popen = io.popen
local real_io_tmpfile = io.tmpfile
local real_os_remove = os.remove
local real_os_rename = os.rename
local real_os_tmpname = os.tmpname
local real_os_execute = os.execute
local real_os_exit = os.exit
local real_loadfile = loadfile
local real_dofile = dofile

local is_windows = package.config:sub(1, 1) == "\\"
local in_run = false
local run_dirty = false
local recording_deps = false
local active_bucket = nil
local target_cwd = ""
local target_cwd_norm = ""
local target_cwd_prefix = ""
local dkjson

-- Redirect default Lua output away from the JSON protocol pipe on proto_out.
real_io_output(proto_err)
io.stdout = proto_err
_G.print = function(...)
  local n = select("#", ...)
  local parts = {}
  for i = 1, n do
    parts[i] = tostring(select(i, ...))
  end
  proto_err:write(table.concat(parts, "\t") .. "\n")
end

local function write_proto(payload)
  proto_out:write(PROTO_PREFIX .. payload .. "\n")
  proto_out:flush()
end

local function is_write_mode(mode)
  if type(mode) ~= "string" then
    return false
  end
  return mode:find("[wa+]") ~= nil
end

local function norm_path(p)
  if type(p) ~= "string" or p == "" then
    return nil
  end
  local s = p:gsub("\\", "/")
  while s:find("//", 1, true) do
    s = s:gsub("//", "/")
  end
  while s:sub(1, 2) == "./" do
    s = s:sub(3)
  end
  if s:find("/%.%./") or s:find("/%./") or s:sub(-3) == "/.." or s:sub(-2) == "/." then
    local parts = {}
    local is_abs = s:sub(1, 1) == "/" or s:match("^%a:/") ~= nil
    local drive = s:match("^(%a:/)")
    local rest = drive and s:sub(4) or (s:sub(1, 1) == "/" and s:sub(2) or s)
    for seg in rest:gmatch("[^/]+") do
      if seg == "." then
        -- skip
      elseif seg == ".." then
        if #parts > 0 and parts[#parts] ~= ".." then
          parts[#parts] = nil
        elseif not is_abs then
          parts[#parts + 1] = ".."
        end
      else
        parts[#parts + 1] = seg
      end
    end
    if drive then
      s = drive .. table.concat(parts, "/")
    elseif is_abs then
      s = "/" .. table.concat(parts, "/")
    else
      s = table.concat(parts, "/")
    end
  end
  return s
end

local function norm_key(p)
  local s = norm_path(p)
  if not s or s == "" then
    return nil
  end
  local cmp = is_windows and s:lower() or s
  if target_cwd_prefix ~= "" and cmp:sub(1, #target_cwd_prefix) == target_cwd_prefix then
    cmp = cmp:sub(#target_cwd_prefix + 1)
  end
  while cmp:sub(1, 2) == "./" do
    cmp = cmp:sub(3)
  end
  return cmp
end

local function is_under_project(p)
  local s = norm_path(p)
  if not s or s == "" then
    return false
  end
  local cmp = is_windows and s:lower() or s
  if target_cwd_prefix ~= "" and cmp:sub(1, #target_cwd_prefix) == target_cwd_prefix then
    return true
  end
  local is_abs = cmp:sub(1, 1) == "/" or cmp:match("^%a:/") ~= nil
  return not is_abs
end

local function record_file(p)
  if recording_deps and active_bucket and type(p) == "string" and p ~= "" then
    local k = norm_key(p)
    if k and k ~= "" then
      active_bucket.files[k] = true
    end
  end
end

local function mark_always_run()
  if recording_deps and active_bucket then
    active_bucket.always_run = true
  end
end

-- Install side-effect and read-dependency wrappers before loading frameworks so
-- any cached upvalues point at the wrapped functions.
io.open = function(filename, mode)
  if in_run then
    if is_write_mode(mode) then
      run_dirty = true
      mark_always_run()
    elseif type(filename) == "string" then
      record_file(filename)
    end
  end
  return real_io_open(filename, mode)
end

io.output = function(...)
  if in_run and select("#", ...) > 0 and type((...)) == "string" then
    run_dirty = true
    mark_always_run()
  end
  return real_io_output(...)
end

if real_io_lines then
  io.lines = function(filename, ...)
    if in_run and type(filename) == "string" then
      record_file(filename)
    end
    return real_io_lines(filename, ...)
  end
end

loadfile = function(filename, ...)
  if in_run and type(filename) == "string" then
    record_file(filename)
  end
  return real_loadfile(filename, ...)
end

dofile = function(filename)
  if in_run and type(filename) == "string" then
    record_file(filename)
  end
  return real_dofile(filename)
end

if real_io_popen then
  io.popen = function(...)
    if in_run then
      run_dirty = true
      mark_always_run()
    end
    return real_io_popen(...)
  end
end

if real_io_tmpfile then
  io.tmpfile = function(...)
    if in_run then
      run_dirty = true
      mark_always_run()
    end
    return real_io_tmpfile(...)
  end
end

os.remove = function(...)
  if in_run then
    run_dirty = true
    mark_always_run()
  end
  return real_os_remove(...)
end

os.rename = function(...)
  if in_run then
    run_dirty = true
    mark_always_run()
  end
  return real_os_rename(...)
end

os.tmpname = function(...)
  if in_run then
    run_dirty = true
    mark_always_run()
  end
  return real_os_tmpname(...)
end

os.execute = function(...)
  if in_run then
    run_dirty = true
    mark_always_run()
  end
  return real_os_execute(...)
end

os.exit = function(code, close)
  if in_run then
    local numeric = 0
    if code == nil or code == true then
      numeric = 0
    elseif code == false then
      numeric = 1
    elseif type(code) == "number" then
      numeric = math.floor(code)
    else
      numeric = 1
    end
    local encoded = dkjson and dkjson.encode({ code = numeric, dirty = true })
      or string.format('{"code":%d,"dirty":true}', numeric)
    write_proto(encoded)
    real_os_exit(numeric, true)
  end
  return real_os_exit(code, close)
end

pcall(require, "luarocks.loader")

dkjson = require("dkjson")
local path = require("pl.path")
local tablex = require("pl.tablex")
local busted_options = require("busted.options")
local busted_core = require("busted.core")
local busted_init = require("busted")
local busted_cli_factory = require("busted.modules.cli")
local busted_filter_loader = require("busted.modules.filter_loader")()
local busted_helper_loader = require("busted.modules.helper_loader")()
local busted_test_file_loader = require("busted.modules.test_file_loader")
local busted_execute = require("busted.execute")
local busted_utils = require("busted.utils")
local busted_compat = require("busted.compatibility")
local luassert = require("luassert")
require("say")
require("busted.luajit")()
-- Pre-load Busted/Luassert internal modules before taking the clean snapshot
-- so they stay warm in package.loaded across mutants.
for _, mod in ipairs({
  "mediator",
  "busted.context",
  "busted.environment",
  "busted.status",
  "busted.block",
  "busted.fixtures",
  "luassert.spy",
  "luassert.mock",
  "luassert.stub",
  "luassert.match",
  "pl.dir",
  "pl.pretty",
  "system",
}) do
  pcall(require, mod)
end

-- Wrap package.searchers (Lua/C/LuaRocks) so require() file resolutions are
-- captured while recording per-spec dependencies.
if type(package.searchers) == "table" then
  for idx = 2, #package.searchers do
    local orig_searcher = package.searchers[idx]
    if type(orig_searcher) == "function" then
      package.searchers[idx] = function(modname)
        local loader, extra = orig_searcher(modname)
        if recording_deps and active_bucket and type(loader) == "function" then
          if type(extra) == "string" then
            record_file(extra)
            if idx >= 3 and is_under_project(extra) then
              mark_always_run()
            end
          else
            local info = debug.getinfo(loader, "S")
            if info and type(info.source) == "string" and info.source:sub(1, 1) == "@" then
              record_file(info.source:sub(2))
            elseif idx >= 3 then
              mark_always_run()
            end
          end
        end
        return loader, extra
      end
    end
  end
end

-- Wrap LuaFileSystem mutators and directory readers when present.
local has_lfs, lfs = pcall(require, "lfs")
if has_lfs and type(lfs) == "table" then
  for _, name in ipairs({ "mkdir", "rmdir", "touch", "link", "chdir", "setmode" }) do
    local real_fn = lfs[name]
    if type(real_fn) == "function" then
      lfs[name] = function(...)
        if in_run then
          run_dirty = true
          mark_always_run()
        end
        return real_fn(...)
      end
    end
  end
  if type(lfs.dir) == "function" then
    local real_lfs_dir = lfs.dir
    lfs.dir = function(...)
      if in_run then
        mark_always_run()
      end
      return real_lfs_dir(...)
    end
  end
  if type(lfs.attributes) == "function" then
    local real_lfs_attr = lfs.attributes
    lfs.attributes = function(filepath, ...)
      if in_run and type(filepath) == "string" then
        record_file(filepath)
      end
      return real_lfs_attr(filepath, ...)
    end
  end
end

local base_cli_args = {}
for i = 1, #arg do
  base_cli_args[i] = arg[i]
end

local neg_args = {}
do
  local i = -1
  while arg[i] ~= nil do
    neg_args[i] = arg[i]
    i = i - 1
  end
end

local options = tablex.update(tablex.copy(busted_options), { standalone = false })
options.output = options.output or "plainTerminal"

local cli = busted_cli_factory(options)
cli:set_name("busted")
local cliArgs, cliErr = cli:parse(base_cli_args)
if not cliArgs then
  proto_err:write(tostring(cliErr) .. "\n")
  real_os_exit(1, true)
end

-- Bail out cleanly on flags that require single-shot Busted execution.
if cliArgs.help or cliArgs.version or cliArgs.coverage or cliArgs["log-success"] or cliArgs.list then
  proto_err:write("lua_worker: unsupported busted option for persistent worker\n")
  real_os_exit(1, true)
end

if cliArgs.directory and cliArgs.directory ~= "" then
  local _, chdir_err = path.chdir(path.normpath(cliArgs.directory))
  if chdir_err then
    proto_err:write("busted: error: " .. tostring(chdir_err) .. "\n")
    real_os_exit(1, true)
  end
end
target_cwd = path.currentdir()
target_cwd_norm = norm_path(target_cwd) or ""
if target_cwd_norm ~= "" then
  local trimmed = target_cwd_norm:gsub("/+$", "")
  target_cwd_prefix = (is_windows and trimmed:lower() or trimmed) .. "/"
end

local loaders_list = cliArgs.loaders or {}
local standard_lua_loader_only = (#loaders_list == 1 and loaders_list[1] == "lua")
for _, loader_name in pairs(loaders_list) do
  require("busted.modules.files." .. loader_name)
end

require("busted.languages.en")
if cliArgs.lang and cliArgs.lang ~= "en" then
  pcall(require, "busted.languages." .. cliArgs.lang)
end

if cliArgs.lpath and #cliArgs.lpath > 0 then
  package.path = (cliArgs.lpath .. ";" .. package.path):gsub(";;", ";")
end
if cliArgs.cpath and #cliArgs.cpath > 0 then
  package.cpath = (cliArgs.cpath .. ";" .. package.cpath):gsub(";;", ";")
end

local dep_prune_eligible = (cliArgs["auto-insulate"] ~= false)
  and ((cliArgs["repeat"] or 1) == 1)
  and (not cliArgs["shuffle-tests"])
  and (not cliArgs["shuffle-files"])
  and (not cliArgs.e or #cliArgs.e == 0)
  and (os.getenv("MUTATOR_LUA_NO_DEP_PRUNE") ~= "1")

-- Save original luassert environments and busted_init metatable so repeated
-- runs neither chain metatables nor lose busted_init.__call.
local busted_init_mt = getmetatable(busted_init)
local assert_call_fn = (debug.getmetatable(luassert) or {}).__call or luassert
local assert_state_call_fn = (debug.getmetatable(luassert.is_true) or {}).__call or luassert.is_true
local base_assert_env = busted_compat.getfenv(assert_call_fn)
local base_assert_state_env = busted_compat.getfenv(assert_state_call_fn)

local function copy_shallow(tbl)
  local out = {}
  for k, v in next, tbl do
    out[k] = v
  end
  return out
end

local function restore_table(target, snapshot)
  for k in next, target do
    if snapshot[k] == nil then
      rawset(target, k, nil)
    end
  end
  for k, v in next, snapshot do
    if rawget(target, k) ~= v then
      rawset(target, k, v)
    end
  end
end

local function restore_global(target, snapshot, mt)
  setmetatable(target, nil)
  restore_table(target, snapshot)
  setmetatable(target, mt)
end

local snap_G_mt = getmetatable(_G)
local snap_G = copy_shallow(_G)
local snap_loaded = copy_shallow(package.loaded)
local snap_preload = copy_shallow(package.preload)
local snap_searchers = copy_shallow(package.searchers)
local snap_path = package.path
local snap_cpath = package.cpath
local snap_io = copy_shallow(io)
local snap_os = copy_shallow(os)
local snap_string = copy_shallow(string)
local snap_table = copy_shallow(table)
local snap_math = copy_shallow(math)

-- Caches that persist across clean mutants in this worker process.
local cached_default_files = nil
local cached_spec_bytecode = {}
local loaded_deps = nil

local function lua_get_trace(filename, info)
  local index = info.traceback:find("\n%s*%[C]")
  info.traceback = info.traceback:sub(1, index)
  return info
end

local function hydrate_deps(raw)
  if type(raw) ~= "table" or type(raw.specs) ~= "table" then
    return nil
  end
  local helper_files = {}
  if type(raw.helper_files) == "table" then
    for _, f in ipairs(raw.helper_files) do
      helper_files[f] = true
    end
  end
  local specs = {}
  for spec_key, entry in pairs(raw.specs) do
    if type(entry) == "table" then
      local files = {}
      if type(entry.files) == "table" then
        for _, f in ipairs(entry.files) do
          files[f] = true
        end
      end
      specs[spec_key] = {
        files = files,
        always_run = entry.always_run == true,
      }
    end
  end
  return {
    helper_always_run = raw.helper_always_run == true,
    helper_files = helper_files,
    specs = specs,
  }
end

local function serialize_deps(helper_bucket, spec_buckets)
  local helper_files = {}
  for k in pairs(helper_bucket.files) do
    helper_files[#helper_files + 1] = k
  end
  table.sort(helper_files)
  local specs = {}
  for spec_key, bucket in pairs(spec_buckets) do
    local files = {}
    for k in pairs(bucket.files) do
      files[#files + 1] = k
    end
    table.sort(files)
    specs[spec_key] = {
      files = files,
      always_run = bucket.always_run == true,
    }
  end
  return {
    helper_always_run = helper_bucket.always_run == true,
    helper_files = helper_files,
    specs = specs,
  }
end

local function build_run_arg(specs, keep_going)
  local run_arg = {}
  for k, v in pairs(neg_args) do
    run_arg[k] = v
  end
  run_arg[0] = "busted"
  local idx = 1
  for i = 1, #base_cli_args do
    run_arg[idx] = base_cli_args[i]
    idx = idx + 1
  end
  if not keep_going then
    run_arg[idx] = "--no-keep-going"
    idx = idx + 1
  end
  for i = 1, #specs do
    run_arg[idx] = specs[i]
    idx = idx + 1
  end
  return run_arg
end

local function resolve_candidate_files(busted, specs)
  local loadTestFiles, loadTestFile, getAllTestFiles = busted_test_file_loader(busted, cliArgs.loaders)
  local loader_opts = {
    excludes = cliArgs["exclude-pattern"],
    verbose = cliArgs.verbose,
    recursive = cliArgs["recursive"],
  }
  local fileList
  if #specs > 0 then
    fileList = getAllTestFiles(specs, cliArgs.pattern, loader_opts)
  else
    if not cached_default_files then
      cached_default_files = getAllTestFiles(cliArgs.ROOT, cliArgs.pattern, loader_opts)
    end
    fileList = cached_default_files
  end
  return fileList, loadTestFiles, loadTestFile
end

local function filter_specs_by_deps(fileList, mutated_key)
  if not dep_prune_eligible or not loaded_deps or not mutated_key or mutated_key == "" then
    return fileList
  end
  if loaded_deps.helper_always_run or loaded_deps.helper_files[mutated_key] then
    return fileList
  end
  local kept = {}
  for i = 1, #fileList do
    local fileName = fileList[i]
    local key = norm_key(fileName)
    local entry = key and loaded_deps.specs[key] or nil
    if not entry
      or entry.always_run
      or entry.files[mutated_key]
      or key == mutated_key
    then
      kept[#kept + 1] = fileName
    end
  end
  if #kept == 0 then
    -- Fail-open: never silently skip the entire suite.
    return fileList
  end
  return kept
end

local function load_spec_cached(busted, loadTestFile, fileName, mutated_key)
  if standard_lua_loader_only and fileName:sub(-4):lower() == ".lua" then
    local key = norm_key(fileName)
    local can_cache = (not mutated_key) or (key ~= mutated_key)
    if can_cache then
      local dumped = cached_spec_bytecode[fileName]
      if dumped then
        local fn = load(dumped, "@" .. fileName, "b")
        if fn then
          return fn, lua_get_trace, nil
        end
      end
    end
    local fn, err = real_loadfile(fileName)
    if not fn then
      busted.publish({ "error", "file" }, { descriptor = "file", name = fileName }, nil, err, {})
      return nil, lua_get_trace, nil
    end
    if can_cache then
      local ok_dump, dumped = pcall(string.dump, fn)
      if ok_dump and type(dumped) == "string" then
        cached_spec_bytecode[fileName] = dumped
      end
    end
    return fn, lua_get_trace, nil
  end
  return loadTestFile(busted, fileName)
end

local function run_busted(specs, keep_going, mutated_key, want_record_deps)
  _G.arg = build_run_arg(specs, keep_going)

  setmetatable(busted_init, busted_init_mt)
  local busted = busted_core()
  busted_init(busted)

  local fileList, _, loadTestFile = resolve_candidate_files(busted, specs)
  local should_record = want_record_deps and dep_prune_eligible and (#specs == 0)
  local selected_files = should_record and fileList or filter_specs_by_deps(fileList, mutated_key)

  -- When running a single spec file (and not recording multi-file deps),
  -- lua_worker already restores _G/package.loaded/luassert right after
  -- run_busted returns, so Busted's per-file insulate snapshot is redundant.
  if not cliArgs["auto-insulate"] or (#selected_files == 1 and not should_record) then
    busted.register("file", "file", {})
  end
  if cliArgs.lazy then
    busted.register("setup", "lazy_setup")
    busted.register("teardown", "lazy_teardown")
  end

  if cliArgs.e then
    for _, stmt in ipairs(cliArgs.e) do
      local fn, err = busted_compat.loadstring(stmt)
      if not fn then
        error(err, 0)
      end
      fn()
    end
  end

  local failures = 0
  local errors = 0
  local quitOnError = not keep_going

  busted.subscribe({ "error" }, function()
    errors = errors + 1
    busted.skipAll = quitOnError
    return nil, true
  end)

  busted.subscribe({ "failure" }, function(element)
    if element.descriptor == "it" then
      failures = failures + 1
    else
      errors = errors + 1
    end
    busted.skipAll = quitOnError
    return nil, true
  end)

  local helper_bucket = { files = {}, always_run = false }
  local spec_buckets = {}
  if should_record then
    busted.subscribe({ "file", "start" }, function(element)
      local key = element and element.name and norm_key(element.name) or nil
      if key then
        local bucket = spec_buckets[key]
        if not bucket then
          bucket = { files = {}, always_run = false }
          spec_buckets[key] = bucket
        end
        active_bucket = bucket
      else
        active_bucket = nil
      end
      return nil, true
    end)
    busted.subscribe({ "file", "end" }, function()
      active_bucket = nil
      return nil, true
    end)
  end

  busted.sort = cliArgs["sort-tests"]
  busted.randomize = cliArgs["shuffle-tests"]
  if cliArgs["shuffle-tests"] or cliArgs["shuffle-files"] then
    busted.randomseed = tonumber(cliArgs.seed) or busted_utils.urandom() or os.time()
  else
    busted.randomseed = tonumber(cliArgs.seed) or os.time()
  end

  if cliArgs.helper and cliArgs.helper ~= "" then
    if should_record then
      recording_deps = true
      active_bucket = helper_bucket
    end
    local ok, err = busted_helper_loader(busted, cliArgs.helper, {
      verbose = cliArgs.verbose,
      language = cliArgs.lang,
      arguments = tablex.copy(cliArgs.Xhelper or {}),
    })
    recording_deps = false
    active_bucket = nil
    if not ok then
      proto_err:write("busted: failed running helper (" .. tostring(cliArgs.helper) .. "): " .. tostring(err) .. "\n")
      return 1, nil
    end
  end

  busted_filter_loader(busted, {
    tags = cliArgs.tags,
    excludeTags = cliArgs["exclude-tags"],
    filter = cliArgs.filter,
    name = cliArgs.name,
    filterOut = cliArgs["filter-out"],
    excludeNamesFile = cliArgs["exclude-names-file"],
    list = false,
    nokeepgoing = quitOnError,
    suppressPending = cliArgs["suppress-pending"],
  })

  if #selected_files == 0 then
    local pattern = cliArgs.pattern[1]
    if #cliArgs.pattern > 1 then
      pattern = "\n\t" .. table.concat(cliArgs.pattern, "\n\t")
    end
    busted.publish({ "error" }, {}, nil, require("say")("output.no_test_files_match"):format(pattern), {})
  else
    for i = 1, #selected_files do
      local fileName = selected_files[i]
      local testFile, getTrace, rewriteMessage = load_spec_cached(busted, loadTestFile, fileName, mutated_key)
      if testFile then
        local file = setmetatable({
          getTrace = getTrace,
          rewriteMessage = rewriteMessage,
        }, {
          __call = testFile,
        })
        busted.executors.file(fileName, file)
      end
    end
  end

  local runs = cliArgs["repeat"] or 1
  local execute = busted_execute(busted)
  if should_record then
    recording_deps = true
  end
  execute(runs, {
    seed = cliArgs.seed,
    shuffle = cliArgs["shuffle-files"],
    sort = cliArgs["sort-files"],
  })
  recording_deps = false
  active_bucket = nil

  busted.publish({ "exit" })

  if failures > 0 or errors > 0 then
    return 1, nil
  end
  if should_record then
    local raw_deps = serialize_deps(helper_bucket, spec_buckets)
    return 0, raw_deps
  end
  return 0, nil
end

local function execute_request(specs, keep_going, mutated_file, want_record_deps)
  run_dirty = false
  recording_deps = false
  active_bucket = nil
  local mutated_key = mutated_file and norm_key(mutated_file) or nil
  local luassert_snap = luassert:snapshot()
  in_run = true
  local ok, code, raw_deps = xpcall(function()
    return run_busted(specs, keep_going, mutated_key, want_record_deps)
  end, debug.traceback)
  in_run = false
  recording_deps = false
  active_bucket = nil

  local cwd_now = path.currentdir()
  if cwd_now ~= target_cwd then
    run_dirty = true
    pcall(path.chdir, target_cwd)
  end

  pcall(luassert_snap.revert, luassert_snap)
  busted_compat.setfenv(assert_call_fn, base_assert_env)
  busted_compat.setfenv(assert_state_call_fn, base_assert_state_env)
  setmetatable(busted_init, busted_init_mt)

  restore_table(io, snap_io)
  restore_table(os, snap_os)
  restore_table(string, snap_string)
  restore_table(table, snap_table)
  restore_table(math, snap_math)
  restore_table(package.loaded, snap_loaded)
  restore_table(package.preload, snap_preload)
  restore_table(package.searchers, snap_searchers)
  package.path = snap_path
  package.cpath = snap_cpath
  restore_global(_G, snap_G, snap_G_mt)
  real_io_output(proto_err)

  if not ok then
    proto_err:write("lua_worker: unhandled error: " .. tostring(code) .. "\n")
    return 1, true, nil
  end
  if run_dirty then
    cached_default_files = nil
    cached_spec_bytecode = {}
    return code, true, nil
  end
  if raw_deps and code == 0 then
    loaded_deps = hydrate_deps(raw_deps)
    return code, false, raw_deps
  end
  return code, false, nil
end

write_proto('{"ready":true}')

while true do
  local line = proto_in:read("*l")
  if not line then
    break
  end
  if line ~= "" then
    local req, _, err = dkjson.decode(line)
    if type(req) ~= "table" then
      proto_err:write("lua_worker: invalid request: " .. tostring(err) .. "\n")
      real_os_exit(2, true)
    end
    if type(req.init_deps) == "table" then
      loaded_deps = hydrate_deps(req.init_deps)
    end
    local specs = type(req.specs) == "table" and req.specs or {}
    local keep_going = req.keep_going == true
    local mutated_file = type(req.mutated_file) == "string" and req.mutated_file or nil
    local want_record_deps = req.record_deps == true
    local code, dirty, deps = execute_request(specs, keep_going, mutated_file, want_record_deps)
    local response = { code = code, dirty = dirty }
    if deps then
      response.deps = deps
    end
    write_proto(dkjson.encode(response))
  end
end
