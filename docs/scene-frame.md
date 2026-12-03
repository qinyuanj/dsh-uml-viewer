# Scene Frame Contract

A `SceneFrame` is the versioned JSON payload emitted by `crates/frame` (`uml-viewer scene --frame` and `uml-viewer resident`) and validated by `packages/contracts/src/scene-frame.ts` before rendering in `packages/client`.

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

## Architecture layer layout

When any component/class in a view carries an architectural `:level` (in source diagrams or proposal views, including when `:wide` is enabled), layout switches to **architecture layer layout**:

- **Vertical top-to-bottom layer bands**: the view stays vertical (`:tb`), ordered top-to-bottom by descending `:level` (outermost / largest `:level` at the top down to innermost level `0` at the bottom) so normal dependencies point downward and violating dependencies point upward.
- **Default single-row natural width**: each architectural level occupies its own horizontal **layer band**, arranged at natural row width by default (using up to three subrows for same-level dependencies) without folding distinct levels onto the same shelf.
- **Intra-band wrapping**: when `:wide` supplies a canvas width budget (`WIDE_HEIGHT * aspect`, default `1220.0` at `1220 / 884`) and a band row overflows it, wrapping happens strictly inside that layer band—splitting at intra-level dependency subrow boundaries before chunking an overflowing subrow—never mixing different levels in one row.
- **Isolated components in band**: components without diagram edges stay in their declared architectural level's band and are ordered at the trailing (right) end of that band rather than extracted into an external grid.
- **Foreign package band**: foreign package ellipses (`:foreign true`, `shape: "oval"`) sit in a dedicated horizontal band below the innermost project layer (level `0` / below all leveled packages) and never widen the horizontal span of project layer bands.
- **Layer separators and component-derived labels**: when two or more distinct architectural levels are present in the view, `crates/scene` emits `:layer-bands` and `crates/frame` emits one `"rule"` and one `"level"` command per architectural level band at the front of `frame.world` using semantic `Role::Muted` (`"muted"`) and `fonts::LEVEL` (`11.0`). Each band's label joins its component names in visual order with `" · "` (same-level components share one band without internal separators). Single-level and unleveled views (as well as the foreign package band) omit decorative layer separators and labels.
- **Full LOD, non-hittable decoration, bounds, and export**: separator `"rule"` and `"level"` items carry `lod: "full"`, `owner: null`, and `dimmed: false`, lead `frame.world` so they paint underneath all packages, classes, and edges, and are rendered by `packages/client` only at `full` detail (`zoom >= 0.4`, hidden in `blocks`/`frames` zoom tiers). Hit testing (`crates/scene/src/hit.rs` and `packages/client`) ignores them so they cannot be selected, hovered, or enter breadcrumbs and carry no quality color, while their `bounds` are included in scene bounds, content/fit bounds (`scene_content_bounds`, `fitCamera`), and exported/painted frames.
- **Intentional trade-off and unleveled fallback**: architecture layer layout prioritizes architectural readability (vertical layer hierarchy and dependency flow) over canvas fill or aspect-ratio folding; tall multi-level diagrams intentionally become narrower and taller with a smaller fit zoom. Unleveled views keep the existing wide layout (`:lr` rotation and aspect-ratio shelf folding under `:wide`, with foreign ellipses stacked vertically on the right).
