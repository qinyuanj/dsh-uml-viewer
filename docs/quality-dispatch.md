# Quality Dispatch (`uml-quality.json`)

`uml-viewer quality <crap|mutate|dry> [args...]` reads optional project configuration from `uml-quality.json` (schema in `docs/uml-quality.schema.json`), applies declared source roots and overrides, runs the underlying tool, and prints a version-1 JSON result record on stdout.

## Result record (version 1)

```json
{
  "version": 1,
  "operation": "crap",
  "projectRoot": "C:\\path\\to\\project",
  "exitCode": 0,
  "validResult": true,
  "crapScope": "whole-tree",
  "configured": true,
  "tool": "crapper",
  "reason": null
}
```

- `validResult: true` gates downstream `uml-viewer ir` runs.
- For `crap`, exit code `0` (pass) and exit code `2` (threshold exceeded with a valid snapshot written) both yield `validResult: true`; exit code `3` or missing snapshots yield `validResult: false`.

## Standard tools vs. custom overrides

- By default, `quality` dispatches to the built-in `crapper`, `mutator`, and `dryer` implementations using `standardTools.sourceRoots` and per-tool options (`crapperOptions`, `mutatorOptions`, `dryerOptions`).
- Custom operation overrides in `uml-quality.json` must resolve to an executable on Windows (`.exe`, `.cmd`, `.bat`) and reject path traversal or invalid wrapper targets.
- Unknown flags, invalid JSON/schema, or out-of-scope file arguments fail closed with a structured result record and non-zero exit code.
