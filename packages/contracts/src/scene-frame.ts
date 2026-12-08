import type { FieldCheck } from './validate.js'
import { at, bool, color, list, num, nums, optNum, optStr, pick, point, points, record, rect, str, utf8Bytes } from './validate.js'

const SCENE_FRAME_SCHEMA = 'dsh-uml-viewer/scene-frame' as const
const SCENE_FRAME_VERSION = 1 as const

export type Lod = 'blocks' | 'frames' | 'full'
export interface FrameColor { role: string; grade?: number | null; ratio?: number | null }
export interface FrameRect { x: number; y: number; w: number; h: number }
export type FramePoint = [number, number]
export interface FrameItem { kind: string; lod: Lod; bounds: FrameRect | null; dimmed: boolean }

export interface PackageItem extends FrameItem {
  kind: 'package'; id: string; rect: FrameRect; text: string | null; band: string
  size: number; maxW: number; missing: boolean; missingCount: number | null
  fill: FrameColor; stroke: FrameColor; strokeWidth: number; ink: FrameColor
  grade: number | null; selected: boolean; related: boolean
}
export interface ClassItem extends FrameItem {
  kind: 'class'; id: string; owner: string | null; rect: FrameRect; shape: string; band: string
  fill: FrameColor; stroke: FrameColor; strokeWidth: number; grade: number | null
  missing: boolean; selected: boolean; hovered: boolean; related: boolean
}
export interface QualityItem extends FrameItem {
  kind: 'quality'; id: string; owner: string | null; of: string; text: string; band: string
  center: FramePoint; radius: number; fill: FrameColor; stroke: FrameColor; ink: FrameColor; grade: number | null
}
export interface MarkerItem extends FrameItem {
  kind: 'marker'; owner: string | null; text: string; at: FramePoint; size: number; ink: FrameColor
}
export interface LevelItem extends FrameItem {
  kind: 'level'; owner: string | null; text: string; at: FramePoint; size: number; ink: FrameColor
}
export interface BandItem extends FrameItem {
  kind: 'band'; owner: string | null; from: FramePoint; to: FramePoint; stroke: FrameColor
}
export interface RuleItem extends FrameItem {
  kind: 'rule'; owner: string | null; from: FramePoint; to: FramePoint; stroke: FrameColor
}
export interface TextItem extends FrameItem {
  kind: 'text'; owner: string | null; line: string; text: string | null
  x: number; top: number; slot: number; size: number; maxW: number
  italic: boolean; bold: boolean; center: boolean; ink: FrameColor
}
export interface NoDataItem extends FrameItem {
  kind: 'no-data'; owner: string | null; text: string; right: number; y: number; size: number; ink: FrameColor
}
export interface ChildWashItem extends FrameItem {
  kind: 'child-wash'; owner: string | null; rect: FrameRect
  marker: { wash: FrameColor; bar: FrameColor; barWidth: number }
}
export interface PortLinkItem extends FrameItem {
  kind: 'port-link'; owner: string | null; behind: FramePoint; tip: FramePoint; stroke: FrameColor
}
export interface PortItem extends FrameItem {
  kind: 'port'; id: string; owner: string | null; rect: FrameRect; text: string
  marked: boolean; fill: FrameColor; stroke: FrameColor; strokeWidth: number; ink: FrameColor
}

export type WorldItem =
  | PackageItem | ClassItem | QualityItem | MarkerItem | LevelItem | BandItem | RuleItem | TextItem
  | NoDataItem | ChildWashItem | PortLinkItem | PortItem

export const KNOWN_WORLD_KINDS: ReadonlySet<string> = new Set([
  'package', 'class', 'quality', 'marker', 'level', 'band', 'rule', 'text',
  'no-data', 'child-wash', 'port-link', 'port',
])

export type HeadKind = 'open' | 'triangle' | 'diamond' | 'diamond-fill'
export interface StrokeEdge {
  kind: 'stroke'; lod: Lod; from: string; to: string; points: FramePoint[]
  stroke: FrameColor; width: number; hot: boolean; warm: boolean; dimmed: boolean
}
export interface HeadEdge {
  kind: 'head'; lod: Lod; from: string; to: string; head: HeadKind; tip: FramePoint; behind: FramePoint
  stroke: FrameColor; fill: FrameColor; width: number; hot: boolean; warm: boolean; dimmed: boolean
}
export interface IndicatorEdge {
  kind: 'indicator'; lod: Lod; id: string; points: FramePoint[]; violating: boolean; fill: FrameColor; dimmed: boolean
}
export type FrameEdge = StrokeEdge | HeadEdge | IndicatorEdge

export interface ChromePopup {
  kind: 'popup'; rect: FrameRect; fill: FrameColor; border: FrameColor
  rows: readonly { text: string; violating: boolean; ink: FrameColor }[]
}
export type ChromeItem = ChromePopup

export interface FrameStyle {
  fonts: { canvas: number; level: number; marker: number; badge: number; port: number; chrome: number }
  widths: { band: number; rule: number; dot: number; portLink: number; dash: number; dashGap: number }
  radius: { class: number; package: number; port: number; rowWash: number }
  dimAlpha: number
  lodZoom: { frames: number; full: number }
  minTextPx: number
  edgeDecimatePx: number
}

export interface FrameHoverRow { text: string; violating: boolean; ink: FrameColor }
export interface FrameHoverEdge { from: string; to: string; viaIds: readonly string[]; rows: readonly FrameHoverRow[] }
export interface FrameHoverIndicator { id: string; points: readonly FramePoint[]; rows: readonly FrameHoverRow[] }
export interface FrameHover { complete: boolean; edges: readonly FrameHoverEdge[]; indicators: readonly FrameHoverIndicator[] }

export type LegendShape = 'rect' | 'oval'
export interface LegendBoxSample { kind: 'box'; shape: LegendShape; fill: FrameColor; stroke: FrameColor; dimmed: boolean }
export interface LegendLineSample { kind: 'line'; stroke: FrameColor; dimmed: boolean }
export interface LegendDotSample { kind: 'dot'; fill: FrameColor }
export interface LegendRampSample { kind: 'ramp'; stops: FrameColor[] }
export type LegendSample = LegendBoxSample | LegendLineSample | LegendDotSample | LegendRampSample
export interface LegendRow { id: string; label: string; sample: LegendSample }
export interface LegendSection { id: string; title: string; rows: LegendRow[] }
export interface Legend { sections: LegendSection[] }

export interface DryMember { file: string; startLine: number; endLine: number; name: string | null; class: string | null }
export interface DryCluster { members: DryMember[]; classes: string[]; weakest: number }
export interface DrySummary {
  candidates: number; attributed: number; unattributed: number; clusters: number
  shownClusters: number; truncated: boolean; weakest: number | null; clusterList: DryCluster[]
}

export interface SceneFrame {
  schema: typeof SCENE_FRAME_SCHEMA
  version: typeof SCENE_FRAME_VERSION
  viewport: { width: number; height: number }
  camera: { x: number; y: number; zoom: number }
  lod: Lod
  waiting: boolean
  style: FrameStyle
  world: WorldItem[]
  edges: FrameEdge[]
  chrome: ChromeItem[]
  legend: Legend
  hover?: FrameHover
  dry?: DrySummary
}

const DRY_LIMITS = { clusters: 64 } as const
const HOVER_LIMITS = { items: 1024, viaIds: 256, rowsPerItem: 128, rows: 2048, bytes: 4096, metadataBytes: 512 * 1024 } as const
const LODS = new Set(['blocks', 'frames', 'full'])
const HEADS = new Set(['open', 'triangle', 'diamond', 'diamond-fill'])
const LEGEND_SHAPES = new Set(['rect', 'oval'])

const nullStr: FieldCheck = (v, l) => (v === null ? null : str(v, l))
const nullNum: FieldCheck = (v, l) => (v === null ? null : num(v, l))

function lod(value: unknown, label: string): Lod {
  const tier = str(value, label)
  if (!LODS.has(tier)) at(label, `unknown level of detail ${JSON.stringify(tier)}`)
  return tier as Lod
}

function headKind(value: unknown, label: string): HeadKind {
  const head = str(value, label)
  if (!HEADS.has(head)) at(label, `unknown arrowhead ${JSON.stringify(head)}`)
  return head as HeadKind
}

const washMarker: FieldCheck = (value, label) =>
  pick(record(value, label), label, { wash: color, bar: color, barWidth: num })

const MARKER_SCHEMA: Record<string, FieldCheck> = { owner: nullStr, text: str, at: point, size: num, ink: color }
const LINE_SCHEMA: Record<string, FieldCheck> = { owner: nullStr, from: point, to: point, stroke: color }

const WORLD_SCHEMAS: Record<string, Record<string, FieldCheck>> = {
  package: { id: str, rect, text: nullStr, band: str, size: num, maxW: num, missing: bool, missingCount: nullNum,
    fill: color, stroke: color, strokeWidth: num, ink: color, grade: nullNum, selected: bool, related: bool },
  class: { id: str, owner: nullStr, rect, shape: str, band: str, fill: color, stroke: color, strokeWidth: num,
    grade: nullNum, missing: bool, selected: bool, hovered: bool, related: bool },
  quality: { id: str, owner: nullStr, of: str, text: str, band: str, center: point, radius: num,
    fill: color, stroke: color, ink: color, grade: nullNum },
  marker: MARKER_SCHEMA,
  level: MARKER_SCHEMA,
  band: LINE_SCHEMA,
  rule: LINE_SCHEMA,
  text: { owner: nullStr, line: str, text: nullStr, x: num, top: num, slot: num, size: num, maxW: num,
    italic: bool, bold: bool, center: bool, ink: color },
  'no-data': { owner: nullStr, text: str, right: num, y: num, size: num, ink: color },
  'child-wash': { owner: nullStr, rect, marker: washMarker },
  'port-link': { owner: nullStr, behind: point, tip: point, stroke: color },
  port: { id: str, owner: nullStr, rect, text: str, marked: bool, fill: color, stroke: color, strokeWidth: num, ink: color },
}

const EDGE_SCHEMAS: Record<string, Record<string, FieldCheck>> = {
  stroke: { from: str, to: str, points, stroke: color, width: num, hot: bool, warm: bool },
  head: { from: str, to: str, head: headKind, tip: point, behind: point, stroke: color, fill: color, width: num, hot: bool, warm: bool },
  indicator: { id: str, points, violating: bool, fill: color },
}

function worldItem(value: unknown, label: string): WorldItem {
  const source = record(value, label)
  const base: FrameItem = {
    kind: str(source.kind, `${label}.kind`),
    lod: lod(source.lod, `${label}.lod`),
    bounds: source.bounds === null || source.bounds === undefined ? null : rect(source.bounds, `${label}.bounds`),
    dimmed: source.dimmed === undefined ? false : bool(source.dimmed, `${label}.dimmed`),
  }
  const schema = WORLD_SCHEMAS[base.kind]
  return (schema ? { ...base, ...pick(source, label, schema) } : { ...source, ...base }) as WorldItem
}

function edge(value: unknown, label: string): FrameEdge {
  const source = record(value, label)
  const base = {
    kind: str(source.kind, `${label}.kind`),
    lod: lod(source.lod, `${label}.lod`),
    dimmed: source.dimmed === undefined ? false : bool(source.dimmed, `${label}.dimmed`),
  }
  const schema = EDGE_SCHEMAS[base.kind]
  return (schema ? { ...base, ...pick(source, label, schema) } : { ...source, ...base }) as FrameEdge
}

function legendSample(value: unknown, label: string): LegendSample {
  const source = record(value, label)
  const kind = str(source.kind, `${label}.kind`)
  switch (kind) {
    case 'box': {
      const shape = str(source.shape, `${label}.shape`)
      if (!LEGEND_SHAPES.has(shape)) at(`${label}.shape`, `unknown legend shape ${JSON.stringify(shape)}`)
      return { kind, shape: shape as LegendShape, fill: color(source.fill, `${label}.fill`),
        stroke: color(source.stroke, `${label}.stroke`), dimmed: bool(source.dimmed, `${label}.dimmed`) }
    }
    case 'line': return { kind, stroke: color(source.stroke, `${label}.stroke`), dimmed: bool(source.dimmed, `${label}.dimmed`) }
    case 'dot': return { kind, fill: color(source.fill, `${label}.fill`) }
    case 'ramp': return { kind, stops: list(source.stops, `${label}.stops`).map((s, i) => color(s, `${label}.stops[${i}]`)) }
    default: return { ...source, kind } as LegendSample
  }
}

function legend(value: unknown, label: string): Legend {
  const source = record(value, label)
  return {
    sections: list(source.sections, `${label}.sections`).map((section, index) => {
      const id = `${label}.sections[${index}]`
      const item = record(section, id)
      return {
        id: str(item.id, `${id}.id`), title: str(item.title, `${id}.title`),
        rows: list(item.rows, `${id}.rows`).map((row, n) => {
          const where = `${id}.rows[${n}]`
          const entry = record(row, where)
          return { id: str(entry.id, `${where}.id`), label: str(entry.label, `${where}.label`), sample: legendSample(entry.sample, `${where}.sample`) }
        }),
      }
    }),
  }
}

function chrome(value: unknown, label: string): ChromeItem {
  const source = record(value, label)
  const kind = str(source.kind, `${label}.kind`)
  if (kind !== 'popup') at(`${label}.kind`, `unknown chrome kind ${JSON.stringify(kind)}; the hover popup is the only one`)
  return {
    kind, rect: rect(source.rect, `${label}.rect`), fill: color(source.fill, `${label}.fill`), border: color(source.border, `${label}.border`),
    rows: list(source.rows, `${label}.rows`).map((row, i) => {
      const where = `${label}.rows[${i}]`, entry = record(row, where)
      return { text: str(entry.text, `${where}.text`), violating: bool(entry.violating, `${where}.violating`), ink: color(entry.ink, `${where}.ink`) }
    }),
  }
}

function boundedText(value: unknown, label: string): string {
  const text = str(value, label)
  if (utf8Bytes(text) > HOVER_LIMITS.bytes) at(label, `must be under ${HOVER_LIMITS.bytes} UTF-8 bytes`)
  return text
}

function hoverRows(value: unknown, label: string): FrameHoverRow[] {
  const rows = list(value, label)
  if (rows.length > HOVER_LIMITS.rowsPerItem) at(label, `must hold at most ${HOVER_LIMITS.rowsPerItem} rows`)
  return rows.map((row, i) => {
    const where = `${label}[${i}]`, entry = record(row, where)
    return { text: boundedText(entry.text, `${where}.text`), violating: bool(entry.violating, `${where}.violating`), ink: color(entry.ink, `${where}.ink`) }
  })
}

function hover(value: unknown, label: string): FrameHover {
  const source = record(value, label)
  const complete = bool(source.complete, `${label}.complete`)
  const rawEdges = list(source.edges, `${label}.edges`)
  const rawIndicators = list(source.indicators, `${label}.indicators`)
  if (rawEdges.length + rawIndicators.length > HOVER_LIMITS.items) at(label, `must hold at most ${HOVER_LIMITS.items} items`)
  const edges = rawEdges.map((entry, i) => {
    const where = `${label}.edges[${i}]`, item = record(entry, where)
    const via = list(item.viaIds, `${where}.viaIds`)
    if (via.length > HOVER_LIMITS.viaIds) at(`${where}.viaIds`, `must hold at most ${HOVER_LIMITS.viaIds} ids`)
    return {
      from: boundedText(item.from, `${where}.from`), to: boundedText(item.to, `${where}.to`),
      viaIds: via.map((id, p) => boundedText(id, `${where}.viaIds[${p}]`)), rows: hoverRows(item.rows, `${where}.rows`),
    }
  })
  const indicators = rawIndicators.map((entry, i) => {
    const where = `${label}.indicators[${i}]`, item = record(entry, where)
    const triangle = points(item.points, `${where}.points`)
    if (triangle.length !== 3) at(`${where}.points`, 'must hold three points')
    return { id: boundedText(item.id, `${where}.id`), points: triangle, rows: hoverRows(item.rows, `${where}.rows`) }
  })
  if (!complete && (edges.length > 0 || indicators.length > 0)) at(label, 'must carry no items when incomplete')
  const rowCount = [...edges, ...indicators].reduce((total, item) => total + item.rows.length, 0)
  if (rowCount > HOVER_LIMITS.rows) at(label, `must hold at most ${HOVER_LIMITS.rows} rows`)
  const parsed = { complete, edges, indicators }
  if (utf8Bytes(JSON.stringify(parsed)) > HOVER_LIMITS.metadataBytes) at(label, 'hover metadata exceeds 512 KiB')
  return parsed
}

function drySummary(value: unknown, label: string): DrySummary {
  const source = record(value, label)
  const raw = list(source.clusterList, `${label}.clusterList`)
  if (raw.length > DRY_LIMITS.clusters) at(`${label}.clusterList`, `must hold at most ${DRY_LIMITS.clusters} clusters`)
  const clusterList = raw.map((entry, i) => {
    const where = `${label}.clusterList[${i}]`, cluster = record(entry, where)
    return {
      members: list(cluster.members, `${where}.members`).map((member, p) => {
        const mLabel = `${where}.members[${p}]`, m = record(member, mLabel)
        return {
          file: boundedText(m.file, `${mLabel}.file`), startLine: num(m.startLine, `${mLabel}.startLine`),
          endLine: num(m.endLine, `${mLabel}.endLine`),
          name: m.name === null || m.name === undefined ? null : boundedText(m.name, `${mLabel}.name`),
          class: m.class === null || m.class === undefined ? null : boundedText(m.class, `${mLabel}.class`),
        }
      }),
      classes: list(cluster.classes, `${where}.classes`).map((id, p) => boundedText(id, `${where}.classes[${p}]`)),
      weakest: num(cluster.weakest, `${where}.weakest`),
    }
  })
  return {
    candidates: num(source.candidates, `${label}.candidates`), attributed: num(source.attributed, `${label}.attributed`),
    unattributed: num(source.unattributed, `${label}.unattributed`), clusters: num(source.clusters, `${label}.clusters`),
    shownClusters: num(source.shownClusters, `${label}.shownClusters`), truncated: bool(source.truncated, `${label}.truncated`),
    weakest: optNum(source.weakest, `${label}.weakest`), clusterList,
  }
}

function style(value: unknown, label: string): FrameStyle {
  const source = record(value, label)
  return {
    fonts: nums(source.fonts, `${label}.fonts`, ['canvas', 'level', 'marker', 'badge', 'port', 'chrome']) as FrameStyle['fonts'],
    widths: nums(source.widths, `${label}.widths`, ['band', 'rule', 'dot', 'portLink', 'dash', 'dashGap']) as FrameStyle['widths'],
    radius: nums(source.radius, `${label}.radius`, ['class', 'package', 'port', 'rowWash']) as FrameStyle['radius'],
    dimAlpha: num(source.dimAlpha, `${label}.dimAlpha`),
    lodZoom: nums(source.lodZoom, `${label}.lodZoom`, ['frames', 'full']) as FrameStyle['lodZoom'],
    minTextPx: num(source.minTextPx, `${label}.minTextPx`),
    edgeDecimatePx: num(source.edgeDecimatePx, `${label}.edgeDecimatePx`),
  }
}

const VALIDATED_FRAMES = new WeakSet<SceneFrame>()

export function validateSceneFrame(value: unknown, label = 'scene frame'): SceneFrame {
  if (typeof value === 'object' && value !== null && VALIDATED_FRAMES.has(value as SceneFrame)) return value as SceneFrame
  const source = record(value, label)
  if (source.schema !== SCENE_FRAME_SCHEMA) at(`${label}.schema`, `must be ${JSON.stringify(SCENE_FRAME_SCHEMA)}`)
  if (source.version !== SCENE_FRAME_VERSION) at(`${label}.version`, `must be ${SCENE_FRAME_VERSION}`)
  const parsed: SceneFrame = {
    schema: SCENE_FRAME_SCHEMA,
    version: SCENE_FRAME_VERSION,
    viewport: nums(source.viewport, `${label}.viewport`, ['width', 'height']) as SceneFrame['viewport'],
    camera: nums(source.camera, `${label}.camera`, ['x', 'y', 'zoom']) as SceneFrame['camera'],
    lod: lod(source.lod, `${label}.lod`),
    waiting: bool(source.waiting, `${label}.waiting`),
    style: style(source.style, `${label}.style`),
    world: list(source.world, `${label}.world`).map((item, i) => worldItem(item, `${label}.world[${i}]`)),
    edges: list(source.edges, `${label}.edges`).map((item, i) => edge(item, `${label}.edges[${i}]`)),
    chrome: list(source.chrome, `${label}.chrome`).map((item, i) => chrome(item, `${label}.chrome[${i}]`)),
    legend: legend(source.legend, `${label}.legend`),
    ...(source.dry === undefined || source.dry === null ? {} : { dry: drySummary(source.dry, `${label}.dry`) }),
    ...(source.hover === undefined || source.hover === null ? {} : { hover: hover(source.hover, `${label}.hover`) }),
  }
  VALIDATED_FRAMES.add(parsed)
  return parsed
}
