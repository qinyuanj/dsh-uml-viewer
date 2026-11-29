import type { ChromeItem, FrameHoverRow, SceneFrame } from '@dsh-uml-viewer/contracts'
import { boundsOfPoints, estimateW, type WorldBounds } from './fit.js'
import { tierOf } from './paint.js'

export type HoverHit =
  | { kind: 'class' | 'port'; id: string }
  | { kind: 'edge'; from: string; to: string }
  | { kind: 'indicator'; id: string; points: readonly Point[] }

export const EDGE_VIOLATING_HOT = 3.2
const EDGE_PAD = 8
const INDICATOR_PAD = 5
const POPUP_BODY = 18

type Point = readonly [number, number]

interface HoverEdgeIndex {
  readonly via: ReadonlyMap<string, readonly string[]>
  readonly viaByClass: ReadonlyMap<string, readonly string[]>
  readonly rows: ReadonlyMap<string, readonly FrameHoverRow[]>
}

interface EdgesIndex {
  readonly boxes: readonly (WorldBounds | null)[]
  readonly indicators: readonly number[]
  readonly strokes: readonly number[]
  readonly byPair: ReadonlyMap<string, readonly number[]>
  readonly byEndpoint: ReadonlyMap<string, readonly number[]>
}

interface WorldHoverIndex {
  readonly targets: readonly { readonly kind: 'class' | 'port'; readonly id: string; readonly rect: { x: number; y: number; w: number; h: number } }[]
  readonly classIndices: ReadonlyMap<string, readonly number[]>
  readonly classNames: ReadonlyMap<string, string>
  readonly truncatedOvals: ReadonlySet<string>
}

const EMPTY_HOVER_INDEX: HoverEdgeIndex = { via: new Map(), viaByClass: new Map(), rows: new Map() }
const hoverIndexCache = new WeakMap<NonNullable<SceneFrame['hover']>, HoverEdgeIndex>()
const edgesIndexCache = new WeakMap<SceneFrame['edges'], EdgesIndex>()
const worldIndexCache = new WeakMap<SceneFrame['world'], WorldHoverIndex>()

function pushIndex<K, V>(map: Map<K, V[]>, key: K, value: V): void {
  const existing = map.get(key)
  if (existing) existing.push(value)
  else map.set(key, [value])
}

function edgesIndexOf(edges: SceneFrame['edges']): EdgesIndex {
  let cached = edgesIndexCache.get(edges)
  if (cached) return cached
  const boxes: (WorldBounds | null)[] = new Array(edges.length)
  const indicators: number[] = []
  const strokes: number[] = []
  const byPair = new Map<string, number[]>()
  const byEndpoint = new Map<string, number[]>()
  for (let i = 0; i < edges.length; i += 1) {
    const edge = edges[i]!
    if (edge.kind === 'indicator') {
      indicators.push(i)
    } else {
      const pair = relationKey(edge.from, edge.to)
      pushIndex(byPair, pair, i)
      pushIndex(byEndpoint, edge.from, i)
      if (edge.to !== edge.from) pushIndex(byEndpoint, edge.to, i)
      if (edge.kind === 'stroke') strokes.push(i)
    }
    boxes[i] = edge.kind === 'head' ? null : boundsOfPoints(edge.points)
  }
  cached = { boxes, indicators, strokes, byPair, byEndpoint }
  edgesIndexCache.set(edges, cached)
  return cached
}

function worldIndexOf(world: SceneFrame['world']): WorldHoverIndex {
  let cached = worldIndexCache.get(world)
  if (cached) return cached
  const targets: { kind: 'class' | 'port'; id: string; rect: { x: number; y: number; w: number; h: number } }[] = []
  const classIndices = new Map<string, number[]>()
  const classNames = new Map<string, string>()
  const ovalIds = new Set<string>()
  const nameLimits = new Map<string, { text: string; size: number; maxW: number }>()
  for (let i = world.length - 1; i >= 0; i -= 1) {
    const item = world[i]!
    if (item.kind === 'port' && item.owner !== null) {
      targets.push({ kind: 'port', id: item.owner, rect: item.rect })
    } else if (item.kind === 'class') {
      targets.push({ kind: 'class', id: item.id, rect: item.rect })
      pushIndex(classIndices, item.id, i)
      if (item.shape === 'oval') ovalIds.add(item.id)
    } else if (item.kind === 'text' && item.line === 'name' && item.owner !== null && item.text) {
      classNames.set(item.owner, item.text)
      nameLimits.set(item.owner, { text: item.text, size: item.slot, maxW: item.maxW })
    }
  }
  const truncatedOvals = new Set<string>()
  for (const id of ovalIds) {
    const info = nameLimits.get(id)
    if (info && estimateW(info.text, info.size) * 0.8 > info.maxW * 0.86) truncatedOvals.add(id)
  }
  cached = { targets, classIndices, classNames, truncatedOvals }
  worldIndexCache.set(world, cached)
  return cached
}

function inBox(box: WorldBounds | null, p: Point, pad: number): boolean {
  return box !== null && p[0] >= box.x0 - pad && p[0] <= box.x1 + pad && p[1] >= box.y0 - pad && p[1] <= box.y1 + pad
}

function hoverIndexOf(frame: SceneFrame): HoverEdgeIndex {
  const hover = frame.hover
  if (!hover || hover.complete !== true) return EMPTY_HOVER_INDEX
  let cached = hoverIndexCache.get(hover)
  if (cached) return cached
  const via = new Map<string, readonly string[]>()
  const viaByClass = new Map<string, string[]>()
  const rows = new Map<string, readonly FrameHoverRow[]>()
  for (const edge of hover.edges) {
    const key = relationKey(edge.from, edge.to)
    via.set(key, edge.viaIds)
    rows.set(key, edge.rows)
    for (const id of edge.viaIds) pushIndex(viaByClass, id, key)
  }
  cached = { via, viaByClass, rows }
  hoverIndexCache.set(hover, cached)
  return cached
}

function classNameOf(frame: SceneFrame, id: string): string | null {
  return worldIndexOf(frame.world).classNames.get(id) ?? null
}

function segmentDistance(p: Point, a: Point, b: Point): number {
  const dx = b[0] - a[0]
  const dy = b[1] - a[1]
  const len2 = dx * dx + dy * dy
  const t = len2 === 0 ? 0 : Math.max(0, Math.min(1, ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2))
  return Math.hypot(p[0] - (a[0] + t * dx), p[1] - (a[1] + t * dy))
}

function nearPolyline(p: Point, points: readonly Point[], pad: number): boolean {
  for (let i = 1; i < points.length; i += 1) {
    if (segmentDistance(p, points[i - 1]!, points[i]!) <= pad) return true
  }
  return false
}

function nearTriangle(p: Point, t: readonly Point[], pad: number): boolean {
  const sign = (a: Point, b: Point): number => (p[0] - b[0]) * (a[1] - b[1]) - (a[0] - b[0]) * (p[1] - b[1])
  const a = sign(t[0]!, t[1]!)
  const b = sign(t[1]!, t[2]!)
  const c = sign(t[2]!, t[0]!)
  const inside = !((a < 0 || b < 0 || c < 0) && (a > 0 || b > 0 || c > 0))
  return inside || nearPolyline(p, [t[0]!, t[1]!, t[2]!, t[0]!], pad)
}

function contains(r: { x: number; y: number; w: number; h: number }, p: Point): boolean {
  return p[0] >= r.x && p[0] <= r.x + r.w && p[1] >= r.y && p[1] <= r.y + r.h
}

export function hoverAt(frame: SceneFrame, world: Point): HoverHit | null {
  const edgeIndex = edgesIndexOf(frame.edges)
  for (const index of edgeIndex.indicators) {
    const edge = frame.edges[index]!
    if (edge.kind === 'indicator' && inBox(edgeIndex.boxes[index] ?? null, world, INDICATOR_PAD)
      && nearTriangle(world, edge.points, INDICATOR_PAD)) {
      return { kind: 'indicator', id: edge.id, points: edge.points }
    }
  }
  for (const target of worldIndexOf(frame.world).targets) {
    if (contains(target.rect, world)) return { kind: target.kind, id: target.id }
  }
  for (let pos = edgeIndex.strokes.length - 1; pos >= 0; pos -= 1) {
    const index = edgeIndex.strokes[pos]!
    const edge = frame.edges[index]!
    if (edge.kind === 'stroke' && inBox(edgeIndex.boxes[index] ?? null, world, EDGE_PAD)
      && nearPolyline(world, edge.points, EDGE_PAD)) {
      return { kind: 'edge', from: edge.from, to: edge.to }
    }
  }
  return null
}

export function sameHover(a: HoverHit | null, b: HoverHit | null): boolean {
  if (a === null || b === null) return a === b
  if (a.kind === 'edge') return b.kind === 'edge' && a.from === b.from && a.to === b.to
  if (a.kind === 'indicator') return b.kind === 'indicator' && a.id === b.id && samePoints(a.points, b.points)
  return b.kind === a.kind && a.id === b.id
}

function samePoints(a: readonly Point[], b: readonly Point[]): boolean {
  return a.length === b.length && a.every((point, index) => point[0] === b[index]![0] && point[1] === b[index]![1])
}

const VIOLATING = new Set(['violation', 'violation-hot'])

function highlightEdge(edge: SceneFrame['edges'][number], hot: boolean, warm: boolean): SceneFrame['edges'][number] {
  if (edge.kind === 'indicator') return edge
  const violating = VIOLATING.has(edge.stroke.role)
  return {
    ...edge,
    stroke: { role: violating ? 'violation-hot' : 'relation-hover' },
    width: violating ? EDGE_VIOLATING_HOT : edge.width,
    hot,
    warm,
    dimmed: false,
  }
}

export function withHover(frame: SceneFrame, hit: HoverHit | null, pointer: Point | null): SceneFrame {
  if (hit === null) return frame
  const hoveredClass = hit.kind === 'class' || hit.kind === 'port' ? hit.id : null
  const edgeIndex = edgesIndexOf(frame.edges)
  let edges = frame.edges
  if (hit.kind === 'edge') {
    const indices = edgeIndex.byPair.get(relationKey(hit.from, hit.to))
    if (indices && indices.length > 0) {
      const nextEdges = frame.edges.slice()
      for (const index of indices) nextEdges[index] = highlightEdge(frame.edges[index]!, true, false)
      edges = nextEdges
    }
  } else if (hoveredClass !== null) {
    const direct = edgeIndex.byEndpoint.get(hoveredClass)
    const viaKeys = hoverIndexOf(frame).viaByClass.get(hoveredClass)
    if ((direct && direct.length > 0) || (viaKeys && viaKeys.length > 0)) {
      const touched = new Set<number>(direct)
      if (viaKeys) {
        for (const key of viaKeys) {
          const pairIndices = edgeIndex.byPair.get(key)
          if (pairIndices) for (const index of pairIndices) touched.add(index)
        }
      }
      if (touched.size > 0) {
        const nextEdges = frame.edges.slice()
        for (const index of touched) nextEdges[index] = highlightEdge(frame.edges[index]!, false, true)
        edges = nextEdges
      }
    }
  }
  let world = frame.world
  if (hoveredClass !== null) {
    const indices = worldIndexOf(frame.world).classIndices.get(hoveredClass)
    if (indices && indices.length > 0) {
      const nextWorld = frame.world.slice()
      for (const index of indices) {
        const item = frame.world[index]!
        if (item.kind === 'class') nextWorld[index] = { ...item, hovered: true }
      }
      world = nextWorld
    }
  }
  const popup = pointer === null ? null : hoverPopup(frame, hit, pointer)
  return {
    ...frame,
    world,
    edges,
    chrome: popup ? withPopup(frame.chrome, popup) : frame.chrome,
  }
}

function withPopup(chrome: readonly ChromeItem[], popup: ChromeItem): ChromeItem[] {
  return [...chrome, popup]
}

function relationKey(from: string, to: string): string {
  return `${from}\u0000${to}`
}

function hoverRows(frame: SceneFrame, hit: HoverHit): readonly FrameHoverRow[] {
  if (frame.hover?.complete !== true) return []
  if (hit.kind === 'edge') {
    return hoverIndexOf(frame).rows.get(relationKey(hit.from, hit.to)) ?? []
  }
  if (hit.kind === 'indicator') return frame.hover.indicators.find(item => item.id === hit.id && samePoints(item.points, hit.points))?.rows ?? []
  return []
}

function showsNamePopup(frame: SceneFrame, hit: HoverHit): hit is { kind: 'class'; id: string } {
  if (hit.kind !== 'class') return false
  const index = worldIndexOf(frame.world)
  if (!index.classNames.has(hit.id)) return false
  return tierOf(frame) !== 'full' || index.truncatedOvals.has(hit.id)
}

export function showsPopup(frame: SceneFrame, hit: HoverHit | null): boolean {
  if (hit === null) return false
  if (hoverRows(frame, hit).length > 0) return true
  return showsNamePopup(frame, hit)
}

function hoverPopup(frame: SceneFrame, hit: HoverHit, pointer: Point): ChromeItem | null {
  const rows = hoverRows(frame, hit)
  if (rows.length > 0) return popup(frame, rows, pointer)
  if (showsNamePopup(frame, hit)) {
    const name = classNameOf(frame, hit.id)
    if (name !== null) {
      return popup(frame, [{ text: name, violating: false, ink: { role: 'ink' } }], pointer)
    }
  }
  return null
}

function popup(frame: SceneFrame, rows: readonly FrameHoverRow[], [mx, my]: Point): ChromeItem {
  const { width, height } = frame.viewport
  const rowStep = POPUP_BODY + 2
  const maxRows = height >= 16 + 2 * rowStep ? Math.max(2, Math.floor((height - 32) / rowStep)) : rows.length
  const visibleRows: readonly FrameHoverRow[] = rows.length > maxRows
    ? [
        ...rows.slice(0, maxRows - 1),
        {
          text: `… +${rows.length - (maxRows - 1)} more`,
          violating: rows.slice(maxRows - 1).some(row => row.violating),
          ink: { role: 'muted' },
        },
      ]
    : rows
  const textW = Math.max(40, ...visibleRows.map(row => estimateW(row.text, POPUP_BODY)))
  const w = Math.min(textW + 16, Math.max(16, width - 16))
  const h = 16 + visibleRows.length * rowStep
  const x = Math.max(8, Math.min(mx, width - w - 8))
  let y = my + 16
  if (y + h > height) y = Math.max(8, my - h - 8)
  if (height >= h + 16) y = Math.max(8, Math.min(y, height - h - 8))
  return { kind: 'popup', rect: { x, y, w, h }, fill: { role: 'popup' }, border: { role: 'line' }, rows: visibleRows }
}
