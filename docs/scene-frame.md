# Scene Frame Contract

A `SceneFrame` is the versioned JSON payload emitted by `crates/frame` (`uml-viewer scene --frame-json` and `uml-viewer resident`) and validated by `packages/contracts/src/scene-frame.ts` before rendering in `packages/client`.

## Top-level structure

- `version`: schema version integer
- `language`: active UI locale (`"zh"` or `"en"`)
- `breadcrumbs`: ordered navigation path from root to current focus
- `viewport` / `bounds`: logical world dimensions and padding
- `nodes`: positioned package/component boxes and class nodes with color role, CRAP/mutation rating, and duplicate markers
- `edges`: routed orthogonal/curved polyline segments, arrow heads, bundle counts, and hit metadata
- `selection` / `detail`: active class or edge detail card (metrics, per-member CRAP/mutation/duplicate rows, source links)
- `duplicates`: bounded duplicate-cluster summary list and unattributed/unmeasured state
- `hover`: bounded hover highlight overlays and edge indicators
- `status` / `warnings`: overlay coverage warnings, stale-metric indicators, and display flags

## Invariants

- Every color uses semantic palette roles from `crates/frame/src/theme.rs` (dark palette parity verified by `crates/frame` tests).
- Unmeasured classes (missing CRAP or mutation data) remain visible with red rating; duplicate structure markers are additive and never alter red/green rating.
- All numeric bounds, token runs, and cluster lists fail closed with explicit limits.
- Contract validation in `packages/contracts` rejects malformed frames before canvas paint.
