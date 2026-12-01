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
local real_io_popen = io.popen
local real_io_tmpfile = io.tmpfile
local real_os_remove = os.remove
local real_os_rename = os.rename
local real_os_tmpname = os.tmpname
local real_os_execute = os.execute
local real_os_exit = os.exit

local in_run = false
local run_dirty = false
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

-- Install side-effect wrappers before loading frameworks so any cached upvalues
-- point at the wrapped functions.
io.open = function(filename, mode)
  if in_run and is_write_mode(mode) then
    run_dirty = true
  end
  return real_io_open(filename, mode)
end

io.output = function(...)
  if in_run and select("#", ...) > 0 and type((...)) == "string" then
    run_dirty = true
  end
  return real_io_output(...)
end

if real_io_popen then
  io.popen = function(...)
    if in_run then
      run_dirty = true
    end
    return real_io_popen(...)
  end
end

if real_io_tmpfile then
  io.tmpfile = function(...)
    if in_run then
      run_dirty = true
    end
    return real_io_tmpfile(...)
  end
end

os.remove = function(...)
  if in_run then
    run_dirty = true
  end
  return real_os_remove(...)
end

os.rename = function(...)
  if in_run then
    run_dirty = true
  end
  return real_os_rename(...)
end

os.tmpname = function(...)
  if in_run then
    run_dirty = true
  end
  return real_os_tmpname(...)
end

os.execute = function(...)
  if in_run then
    run_dirty = true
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

-- Wrap LuaFileSystem mutators when present.
local has_lfs, lfs = pcall(require, "lfs")
if has_lfs and type(lfs) == "table" then
  for _, name in ipairs({ "mkdir", "rmdir", "touch", "link", "chdir", "setmode" }) do
    local real_fn = lfs[name]
    if type(real_fn) == "function" then
      lfs[name] = function(...)
        if in_run then
          run_dirty = true
        end
        return real_fn(...)
      end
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
local target_cwd = path.currentdir()

for _, loader_name in pairs(cliArgs.loaders or {}) do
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
local snap_path = package.path
local snap_cpath = package.cpath
local snap_io = copy_shallow(io)
local snap_os = copy_shallow(os)
local snap_string = copy_shallow(string)
local snap_table = copy_shallow(table)
local snap_math = copy_shallow(math)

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

local function run_busted(specs, keep_going)
  _G.arg = build_run_arg(specs, keep_going)

  setmetatable(busted_init, busted_init_mt)
  local busted = busted_core()
  busted_init(busted)

  if not cliArgs["auto-insulate"] then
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

  busted.sort = cliArgs["sort-tests"]
  busted.randomize = cliArgs["shuffle-tests"]
  if cliArgs["shuffle-tests"] or cliArgs["shuffle-files"] then
    busted.randomseed = tonumber(cliArgs.seed) or busted_utils.urandom() or os.time()
  else
    busted.randomseed = tonumber(cliArgs.seed) or os.time()
  end

  if cliArgs.helper and cliArgs.helper ~= "" then
    local ok, err = busted_helper_loader(busted, cliArgs.helper, {
      verbose = cliArgs.verbose,
      language = cliArgs.lang,
      arguments = tablex.copy(cliArgs.Xhelper or {}),
    })
    if not ok then
      proto_err:write("busted: failed running helper (" .. tostring(cliArgs.helper) .. "): " .. tostring(err) .. "\n")
      return 1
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

  local rootFiles = (#specs > 0) and specs or cliArgs.ROOT
  local testFileLoader = busted_test_file_loader(busted, cliArgs.loaders)
  testFileLoader(rootFiles, cliArgs.pattern, {
    excludes = cliArgs["exclude-pattern"],
    verbose = cliArgs.verbose,
    recursive = cliArgs["recursive"],
  })

  local runs = cliArgs["repeat"] or 1
  local execute = busted_execute(busted)
  execute(runs, {
    seed = cliArgs.seed,
    shuffle = cliArgs["shuffle-files"],
    sort = cliArgs["sort-files"],
  })

  busted.publish({ "exit" })

  if failures > 0 or errors > 0 then
    return 1
  end
  return 0
end

local function execute_request(specs, keep_going)
  run_dirty = false
  local luassert_snap = luassert:snapshot()
  in_run = true
  local ok, result = xpcall(function()
    return run_busted(specs, keep_going)
  end, debug.traceback)
  in_run = false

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
  package.path = snap_path
  package.cpath = snap_cpath
  restore_global(_G, snap_G, snap_G_mt)
  real_io_output(proto_err)

  if not ok then
    proto_err:write("lua_worker: unhandled error: " .. tostring(result) .. "\n")
    return 1, true
  end
  return result, run_dirty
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
    local specs = type(req.specs) == "table" and req.specs or {}
    local keep_going = req.keep_going == true
    local code, dirty = execute_request(specs, keep_going)
    write_proto(dkjson.encode({ code = code, dirty = dirty }))
  end
end
