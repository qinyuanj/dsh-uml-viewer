# Windows Mutation Testing

`uml-viewer mutate` executes mutation testing natively on Windows x64 using per-worker isolated directory copies and Windows Job Objects.

## Isolation model

Each worker runs in a private copy slot under the scratch layout (`project`, `home`, `temp`, `appdata`, `output`, `mutation`, `lua-coverage`):
- The project tree is copied into the worker slot with heavy build artifacts excluded or linked safely per language.
- Mutants are written only inside the worker copy; the real workspace is never modified.
- Every child process is attached to a Windows Job Object configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, ensuring abrupt termination or `CTRL_BREAK` cleans up the full process tree.
- Stale worker copy slots left behind by an abrupt kill are swept automatically on the next run.

## Key options

- `--copy <../path>`: copies a sibling file or directory outside `--root` into the worker slot for packages whose tests read parent-directory assets. Paths naming reserved slot directories (`project`, `home`, `temp`, `appdata`, `output`, `mutation`, `lua-coverage`) or `..` itself are rejected.
- `--reuse-coverage`: reuses coverage reports already produced on disk (for example, by a preceding `uml-viewer quality crap` run) instead of re-running instrumented coverage collection.
- `--changed-input <path>` / `--deleted-input <path>` / `--confirm-changed-inputs`: scopes the test-input digest for incremental mutation runs.
- `--lines <file:start-end>`: restricts mutation sites to specific line ranges (used by CI differential runs).

## Supported languages

- **Rust**: `cargo nextest run --max-fail 1:immediate ... && cargo test --doc` (requires `cargo-nextest`; never silently falls back to `cargo test`)
- **TypeScript / JavaScript**: Vitest (`node_modules\.bin\vitest.cmd`) or Node test runner with LCOV coverage
- **Python**: `pytest` with `coverage` LCOV output
- **Lua**: Lua 5.4 with Busted, LuaCov, `cluacov`, and `luacov-reporter-lcov` via persistent Lua worker processes
- **Go**: `go test` with native Go coverage profiles
- **Java**: Maven (`mvn.cmd`) with JaCoCo XML reports
- **Clojure**: Clojure CLI (`clj`) / Babashka with Cloverage HTML or LCOV reports

## Output

Results are published atomically to `.metrics/mutate/<file-key>.edn` with `:isolation :copy` and joined by the IR overlay during `uml-viewer ir`.
