# Resident Protocol

`uml-viewer resident` runs a long-lived newline-delimited JSON (NDJSON) session over stdin/stdout between `packages/host` and the Rust `viewer-session` crate.

## Transport

- One UTF-8 JSON object per line, `\n`-terminated.
- Oversized input lines are capped and rejected with a structured error without crashing the session.
- `stdin` receives commands; `stdout` emits `frame`, `status`, `source`, `context`, `saved`, or `error` envelopes.

## Commands

- `load`: load an IR EDN file (or transition to `waiting` when the IR file is missing) and watch for hot-reload changes
- `navigate`: drill into a package/class focus, go `back`, or jump to `root`
- `select` / `clearSelection`: select a class, package, or edge to open detail cards
- `hover`: compute bounded hover highlights and bundled-edge indicators
- `declutter` / `toggleTriangles` / `setLanguage`: update display flags (`zh` / `en`) and re-render the frame
- `search` / `locate`: query classes and components or reveal a target symbol
- `openSource` / `scrollSource` / `closeSource`: inspect source files with path-escape and Windows junction protection
- `saveDisplay` / `restoreDisplay`: persist and restore view state fingerprinted against the loaded IR bytes
- `qualityTarget` / `context`: resolve a class or component to its source files for companion requests and quality runs
- `reload` / `shutdown`: re-read the IR/metrics snapshots or terminate cleanly

## `source` Event Contract

The `source` event carries the raw file text instead of pre-split or pre-tokenized rows so large files open without server-side tokenization overhead or JSON expansion:

```json
{
  "version": 1,
  "seq": 5,
  "event": "source",
  "source": {
    "file": "D:/project/src/order.rs",
    "title": "src/order.rs:1",
    "line": 1,
    "lang": "rust",
    "text": "pub fn place() {}\n"
  }
}
```

- `line` is `null` (module view) or a 1-based integer within `1..=rowCount` (`rowCount` is `1 +` the number of `\n` bytes in `text`).
- The client builds a single-pass `Int32Array` line-start index and tokenizes only the visible viewport window, soft-truncating display lines above 4,096 characters with an in-place expand control.
- Bounds (`SOURCE_LIMITS`):
  - `maxFileBytes`: `4 * 1024 * 1024` (4 MiB UTF-8)
  - `maxRows`: `200_000`
  - `maxEventBytes`: `8 * 1024 * 1024` (8 MiB)
  - `maxPathBytes`: `4096`
  - `maxLangBytes`: `64`

## Error and recovery semantics

- Missing IR files produce a `waiting` status instead of exiting.
- Invalid IR or policy parse errors emit an `error` message and recover automatically once valid bytes are written.
- Path traversal (`..`) and Windows junctions escaping the project root are refused before reading source files.
