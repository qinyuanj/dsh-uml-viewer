# dsh-uml-viewer

Interactive UML diagram viewer and code-quality plugin for DSH on Windows x64.

The repository ships a single native Windows x64 Rust binary (`uml-viewer.exe`) and the DSH plugin workspace (`packages/contracts`, `packages/host`, `packages/client`, `packages/e2e`).

## Platform support

Windows x64 (`win32-x64`) is the sole supported host and delivery target.

## Capabilities

- **IR generation (`uml-viewer ir <policy.edn> [out.edn]`)**: scans Rust, TypeScript, Python, and Lua source roots declared in a policy EDN file, joins `.metrics/crap.edn`, `.metrics/mutate/*.edn`, and `.metrics/dry.edn`, and emits the diagram IR.
- **Resident viewer session (`uml-viewer resident`)**: NDJSON stdio session backing the DSH panel with canvas layout, navigation, declutter, search, source preview, duplicate-cluster views, and quality overlays.
- **Scene export (`uml-viewer scene`)**: headless geometry and frame JSON export for testing and inspection.
- **Quality tools (`uml-viewer crap | mutate | dry | quality`)**:
  - `crap`: CRAP score and coverage measurement across Rust, TypeScript, Python, Lua, Go, Java, and Clojure.
  - `mutate`: Windows per-worker copy-isolated mutation testing (`--reuse-coverage`, `--copy`, `--changed-input`, `--lines`).
  - `dry`: duplicate structure detection written to `.metrics/dry.edn`.
  - `quality`: unified dispatch applying `uml-quality.json` scope and printing a version-1 JSON result record.

## Prerequisites

- Rust toolchain pinned in `rust-toolchain.toml`
- `cargo-nextest` (`cargo install cargo-nextest --locked`) for Rust mutation runs and workspace test runs
- Node.js 24 and pnpm (plugin packages and packaging scripts)
- Python 3.11+ (`scripts/check.py` and CI scripts)
- Git

## Build and test

```powershell
cargo build --release --locked
python scripts/check.py
cargo fmt --all -- --check
pnpm install --frozen-lockfile
pnpm typecheck
pnpm build
pnpm test
pnpm validate:manifest
pnpm version:check
pnpm test:package
```

## Quality refresh workflow

```powershell
.\target\release\uml-viewer.exe quality crap
.\target\release\uml-viewer.exe quality mutate --reuse-coverage <changed-files...>
.\target\release\uml-viewer.exe quality dry
.\target\release\uml-viewer.exe ir examples/uml-viewer.policy.edn
```

Run IR generation only after `quality` prints a result record with `"validResult": true`. Never hand-edit `examples/uml-viewer.edn`.

## Repository layout

- `crates/`: Rust workspace (`edn`, `platform`, `ir`, `scene`, `frame`, `viewer-session`, `quality-core`, `crapper`, `mutator`, `dryer`, `quality-dispatch`, `uml-viewer`)
- `packages/`: DSH plugin packages (`contracts`, `host`, `client`, `e2e`)
- `scripts/`: verification, CI routing, packaging, and release tooling
- `docs/`: protocol, schema, plugin development, E2E harness, mutation, and release documentation
- `fonts/`: bundled Sarasa Mono SC font face
- `examples/`: repository self-diagram policy (`examples/uml-viewer.policy.edn`) and generated IR

## Documentation

- [Plugin development](docs/plugin-development.md)
- [Windows mutation testing](docs/mutation-windows.md)
- [Quality dispatch](docs/quality-dispatch.md)
- [Resident protocol](docs/resident-protocol.md)
- [Scene frame contract](docs/scene-frame.md)
- [E2E harness](docs/e2e-harness.md)
- [CI routing](docs/ci-routing.md)
- [Releasing](docs/releasing.md)
- [Companion rules](docs/companion-rules.md)
