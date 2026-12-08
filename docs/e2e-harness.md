# Windows E2E Harness

Browser acceptance tests live in `packages/e2e` and exercise the packaged `dsh-uml-viewer` plugin inside an isolated Windows DSH instance driven by Playwright.

## Isolation contract

Every browser run uses a scratch `DSH_HOME` located outside the repository checkout (never the user's live DSH profile). `packages/e2e/scratch-scope.mjs` enforces that scratch paths stay out of the working tree.

Environment variables set per lane:
- `DSH_HOME`: isolated scratch directory for the run
- `UML_VIEWER_BIN`: path to the built `target\release\uml-viewer.exe` binary
- `COREPACK_HOME` and `PLAYWRIGHT_BROWSERS_PATH`: directed to scratch/cache locations so runs stay hermetic

## Running the suite

```powershell
cargo build --release --locked
pnpm build
pnpm --filter @dsh-uml-viewer/e2e test
```

Playwright specs (`packages/e2e/*.spec.mjs`) run against the local DSH web server started by `packages/e2e/dsh-web.mjs` and orchestrated by `packages/e2e/lane.mjs`:
- `panel.spec.mjs`: panel startup, frame rendering, status states
- `navigation.spec.mjs`: drill-down, back/breadcrumb navigation, declutter, zoom/pan
- `action-bar.spec.mjs`: toolbar actions, locate, search, language toggle
- `overlays.spec.mjs`: class cards, source preview, duplicate markers, coverage overlays
- `toolviews.spec.mjs`: duplicate clusters, CRAP/mutation summaries, views
- `quality.spec.mjs`: serialized quality execution and result handling
- `requests.spec.mjs` & `view-requests.spec.mjs`: companion request flow and view proposals
- `upgrade.spec.mjs`: archive upgrade and persistence verification

## Fixtures and helpers

- `packages/e2e/projects.mjs`: scratch project creation and cleanup
- `packages/e2e/canvas.mjs`: canvas coordinate hit-testing and frame inspection helpers
- `packages/e2e/view-companion.mjs`: companion request stubbing and verification
- `packages/e2e/upgrade-evidence.mjs`: upgrade check helpers
- `packages/e2e/scratch-scope.mjs`: validates scratch directory boundaries
