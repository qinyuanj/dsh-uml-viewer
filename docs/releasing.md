# Release packaging and publishing

Status (2026-12-01): `v2.0.0` is the latest verified **published** release.

The Status line above is machine-checked by `node scripts/release-drift.mjs` against npm `dist-tags.latest` and git `v*` tags. Keep its exact grammar:

    Status (YYYY-MM-DD): `vX.Y.Z` is the latest verified **published** release.

## Published packages (Windows x64 only)

Every tag release publishes two npm archives:
1. `@dsh-uml-viewer/win32-x64`: native Windows x64 `bin/uml-viewer.exe` and bundled `fonts/`
2. `dsh-uml-viewer`: DSH plugin manifest, compiled host/client packages, `README.md`, `docs/plugin-development.md`, and `LICENSE`

## Release workflow

`.github/workflows/package-release.yml` runs on `windows-latest` when a `v*` tag is pushed or triggered manually:
1. `pnpm version:check` verifies version parity across `package.json`, `manifest.json`, workspace `package.json`s, `Cargo.toml`, and the git tag.
2. `cargo build --release --locked` builds `target\release\uml-viewer.exe`.
3. `pnpm build` builds `packages/contracts`, `packages/host`, and `packages/client`.
4. `node scripts/package.mjs` packages and validates both tarballs (`dsh-uml-viewer` and `@dsh-uml-viewer/win32-x64`).
5. `node scripts/release.mjs plan` checks the publish plan and archive inventory; after `release` environment approval, `publish` uploads both archives with SLSA provenance.

## Local verification

```powershell
pnpm version:check
pnpm validate:manifest
pnpm test:package
node scripts/release-drift.mjs
```
