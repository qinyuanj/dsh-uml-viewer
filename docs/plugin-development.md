# Plugin Development (Windows x64)

`dsh-uml-viewer` is a DSH plugin workspace composed of three runtime packages plus the Playwright E2E package:

- `packages/contracts`: shared TypeScript types, NDJSON/frame validation, and serialization helpers
- `packages/host`: DSH host plugin entry point, resident binary management, serialized quality queue, and companion prompt integration (`docs/companion-rules.md`)
- `packages/client`: canvas renderer, interaction controller, popovers, and panel UI
- `packages/e2e`: Windows Playwright browser acceptance suite

## Binary resolution

The host resolves `uml-viewer.exe` in this order:
1. `UML_VIEWER_BIN` environment variable (used during local development and E2E testing)
2. Installed platform package `@dsh-uml-viewer/win32-x64` (`bin/uml-viewer.exe`)

Always point `UML_VIEWER_BIN` at `.\target\release\uml-viewer.exe` when testing local Rust changes against a scratch DSH home.

## Workspace checks

```powershell
pnpm install --frozen-lockfile
pnpm typecheck
pnpm build
pnpm test
pnpm validate:manifest
pnpm version:check
pnpm test:package
```

## Isolated DSH testing

Always test with a scratch `DSH_HOME` directory outside this repository so your live DSH profile stays untouched:

```powershell
$env:DSH_HOME = "$env:TEMP\dsh-uml-viewer-scratch"
$env:UML_VIEWER_BIN = (Resolve-Path .\target\release\uml-viewer.exe).Path
```

Build the release binary first (`cargo build --release --locked`) and rebuild plugin packages (`pnpm build`) before launching DSH.

## Packaging

`pnpm pack:archives` invokes `scripts/package.mjs` to stage and verify both npm archives:
- `dsh-uml-viewer` (main plugin package containing `manifest.json`, compiled host/client bundles, `README.md`, `docs/plugin-development.md`, `LICENSE`)
- `@dsh-uml-viewer/win32-x64` (Windows x64 native archive containing `bin/uml-viewer.exe` and bundled `fonts/`)

## Companion rules

Prompt and panel interaction constraints live in `docs/companion-rules.md`, which is embedded into `packages/host/src/prompt.ts` at build time and line-ending guarded (LF) by `scripts/test_line_endings.py`.
