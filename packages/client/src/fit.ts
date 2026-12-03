import type { SceneFrame } from '@dsh-uml-viewer/contracts'

export const CHAR_W = 8.0

const WIDE: readonly [number, number][] = [
  [0x1100, 0x115f],
  [0x2e80, 0x303e],
  [0x3041, 0x33ff],
  [0x3400, 0x4dbf],
  [0x4e00, 0x9fff],
  [0xa000, 0xa4cf],
  [0xac00, 0xd7a3],
  [0xf900, 0xfaff],
  [0xfe30, 0xfe4f],
  [0xff00, 0xff60],
  [0xffe0, 0xffe6],
]

function units(codePoint: number): number {
  if (codePoint >= 0x10000) return 2
  for (const [lo, hi] of WIDE) {
    if (codePoint >= lo && codePoint <= hi) return 2
  }
  return 1
}

export function textWidth16(text: string): number {
  let n = 0
  for (const c of text) {
    n += units(c.codePointAt(0)!)
  }
  return n
}

export function estimateW(text: string, size: number): number {
  return (textWidth16(text) * CHAR_W * size) / 16.0
}

export function fittedSize(
  measure: (size: number, text: string) => number,
  size: number,
  text: string,
  maxW: number,
  bold: boolean,
  italic: boolean,
): number {
  const width = (s: number) => measure(s, text) + (bold ? s * 0.05 : 0) + (italic ? s * 0.2 : 0)
  const nominal = Math.max(1, Math.floor(size))
  const natural = width(nominal)
  if (natural <= maxW || natural <= 0) return nominal
  let px = Math.min(Math.floor((nominal * Math.max(0, maxW)) / natural), nominal - 1)
  while (px >= 1 && width(px) > maxW) px -= 1
  return px
}

export function truncateText(
  measure: (size: number, text: string) => number,
  size: number,
  text: string,
  maxW: number,
  bold: boolean,
  italic: boolean,
): string {
  const width = (candidate: string) => measure(size, candidate) + (bold ? size * 0.05 : 0) + (italic ? size * 0.2 : 0)
  if (width(text) <= maxW) return text
  const chars = Array.from(text)
  let lo = 0
  let hi = chars.length
  while (lo < hi) {
    const mid = Math.ceil((lo + hi) / 2)
    if (width(`${chars.slice(0, mid).join('')}…`) <= maxW) lo = mid
    else hi = mid - 1
  }
  return lo > 0 ? `${chars.slice(0, lo).join('')}…` : '…'
}

export function fontPx(size: number, zoom: number): number {
  return Math.max(1, Math.round(size * zoom))
}

export function cornerPx(radius: number, zoom: number): number {
  const r = radius * zoom
  return r < 2 ? 0 : r
}

const MEASURE_CACHE_LIMIT = 4096
let measureGeneration = 0
const measures = new WeakMap<CanvasRenderingContext2D, { generation: number; measure: Measure }>()

export function resetMeasureCache(): void {
  measureGeneration += 1
}

export function measureFor(canvas: CanvasRenderingContext2D): Measure {
  const entry = measures.get(canvas)
  if (entry && entry.generation === measureGeneration) return entry.measure
  const measure = new Measure(canvas)
  measures.set(canvas, { generation: measureGeneration, measure })
  return measure
}

export class Measure {
  private readonly canvas: CanvasRenderingContext2D
  private readonly cache = new Map<string, number>()

  public constructor(canvas: CanvasRenderingContext2D) {
    this.canvas = canvas
  }

  public measure(size: number, text: string): number {
    const bucket = Math.round(size * 2) / 2
    const key = `${bucket}\u0000${text}`
    const cached = this.cache.get(key)
    if (cached !== undefined) {
      this.cache.delete(key)
      this.cache.set(key, cached)
      return cached
    }
    this.canvas.font = `${bucket}px "UML Viewer Sarasa", monospace`
    const width = this.canvas.measureText(text).width
    if (this.cache.size >= MEASURE_CACHE_LIMIT) {
      const oldest = this.cache.keys().next().value
      if (oldest !== undefined) this.cache.delete(oldest)
    }
    this.cache.set(key, width)
    return width
  }
}

export interface ViewTransform {
  x: number
  y: number
  zoom: number
  minWorld: number
}

export function viewTransform(frame: SceneFrame, _width: number, _height: number): ViewTransform {
  const zoom = frame.camera.zoom
  return {
    x: frame.camera.x,
    y: frame.camera.y,
    zoom,
    minWorld: frame.style.minTextPx / zoom,
  }
}

export function worldToScreen(v: ViewTransform, x: number, y: number): [number, number] {
  return [(x - v.x) * v.zoom, (y - v.y) * v.zoom]
}

export function screenToWorld(v: ViewTransform, sx: number, sy: number): [number, number] {
  return [sx / v.zoom + v.x, sy / v.zoom + v.y]
}

export function cssToWorld(
  frame: SceneFrame,
  bounds: { width: number; height: number },
  cssX: number,
  cssY: number,
): [number, number] | null {
  if (!(bounds.width > 0) || !(bounds.height > 0)) return null
  const fx = cssX * frame.viewport.width / bounds.width
  const fy = cssY * frame.viewport.height / bounds.height
  return screenToWorld(viewTransform(frame, frame.viewport.width, frame.viewport.height), fx, fy)
}

export function rectVisible(v: ViewTransform, w: number, h: number): boolean {
  return w * v.zoom >= 1 && h * v.zoom >= 1
}

export interface WorldBounds {
  readonly x0: number
  readonly y0: number
  readonly x1: number
  readonly y1: number
}

export function boundsOfPoints(points: readonly (readonly [number, number])[]): WorldBounds | null {
  if (points.length === 0) return null
  let x0 = Infinity
  let y0 = Infinity
  let x1 = -Infinity
  let y1 = -Infinity
  for (const [x, y] of points) {
    if (x < x0) x0 = x
    if (y < y0) y0 = y
    if (x > x1) x1 = x
    if (y > y1) y1 = y
  }
  return { x0, y0, x1, y1 }
}

export function inViewport(
  x: number,
  y: number,
  w: number,
  h: number,
  width: number,
  height: number,
  pad = 0,
): boolean {
  return x + w + pad >= 0 && x - pad <= width && y + h + pad >= 0 && y - pad <= height
}
